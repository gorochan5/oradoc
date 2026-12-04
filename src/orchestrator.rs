//! Pipeline extraction orchestrator executing the 13-stage documentation workflow.
//!
//! Conforms to:
//! - SRS.md §4.1 (Decoupled extraction and rendering stages)
//! - SRS.md §6.1 & §6.2 (Global configuration and Oracle session pool singletons)
//! - SRS.md §7 (Oracle connection requirements & pool bounds)
//! - SRS.md §8 (Object families)
//! - SRS.md §9 (Oracle Metadata Sources)
//! - SRS.md §10 (DDL Requirements)
//! - SRS.md §11 (Internal Domain Model AST)
//! - SRS.md §12 (Relationship Model: physical relationships)
//! - SRS.md §13 (Output Layout: `schema/` directory hierarchy)
//! - SRS.md §14 (Generated Markdown)
//! - SRS.md §15 (README / Index Generation)
//! - SRS.md §17 (Concurrency bounded by `pool_max`)
//! - SRS.md §18 (Logging & Extraction Summary)
//! - SRS.md §19 (Error Handling & Contextual Propagation)
//! - SRS.md §20 (Security Requirements: Password Redaction & Filesystem Guard)
//! - SRS.md §21 (Determinism Requirements)
//! - SRS.md §23 (CLI Expectations: `oradoc`, `oradoc --config <PATH>`, `oradoc --test`)
//! - SRS.md §24 (Operational Flow: 13-stage lifecycle)
//! - FRD.md §2 (UC-01, UC-02, UC-03, UC-04, UC-05, UC-06)
//! - FRD.md §11 (13-Stage Extraction Sequence)
//! - FRD.md §12 (Concurrency Requirements & `JoinSet`)
//! - FRD.md §13 (Failure Behaviour: Object-level, Initialization, Output)
//! - FRD.md §14 (Extraction Summary console table & exit code resolution)

#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::SystemTime;

use crate::accounting::{ExitCode, ExtractionSummary, ObjectError};
use crate::cli::{self, CliArgs};
use crate::config::{self, Config};
use crate::db::{self, PoolConfig};
use crate::fs_guard::FsGuard;
use crate::graph::RelationshipGraph;
use crate::model::package::Package;
use crate::model::routine::Routine;
use crate::model::synonym::Synonym;
use crate::model::table::Table;
use crate::model::trigger::Trigger;
use crate::model::{Index, ObjectKey, ObjectType, SchemaModel};
use crate::offline;
use crate::progress;
use crate::render;
use crate::repository::{self, attach_constraints_to_tables, attach_dependencies_to_all};
use crate::telemetry;

/// Generates an ISO-8601 UTC timestamp string without external chrono dependency.
#[must_use]
pub fn current_iso_timestamp() -> String {
    let now = SystemTime::now();
    let duration = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = duration.as_secs();

    let sec = (total_secs % 60) as u32;
    let min = ((total_secs / 60) % 60) as u32;
    let hour = ((total_secs / 3600) % 24) as u32;

    let days = (total_secs / 86400) as i64;
    // Euclidean Affine algorithm converting days since 1970-01-01 to (Y, M, D)
    let z = days + 719468;
    let era = (if z >= 0 { z } else { z - 146096 }) / 146097;
    let doe = (z - era * 146097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };

    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

/// DDL extraction payload returned by asynchronous worker tasks.
#[derive(Debug)]
enum DdlResult {
    /// Single DDL string for tables, views, routines, triggers, indexes, synonyms.
    Single(Option<String>),
    /// Distinct specification and body DDL strings for PL/SQL packages.
    Package {
        spec: Option<String>,
        body: Option<String>,
    },
}

/// Primary orchestrator entrypoint executing the requested CLI command or pipeline.
///
/// Dispatches based on parsed CLI arguments:
/// - `--help` -> print help and exit with Success (0).
/// - `--version` -> print version and exit with Success (0).
/// - `--check-config` -> validate configuration and exit.
/// - `--check-connection` -> test Oracle database connectivity (`SELECT 1 FROM DUAL`) and exit.
/// - `--offline-demo` -> run offline mock ERP extraction without Oracle connectivity.
/// - Default -> execute full 13-stage live extraction pipeline.
pub async fn run(args: CliArgs) -> ExitCode {
    if args.help {
        cli::print_help();
        return ExitCode::Success;
    }

    if args.version {
        cli::print_version();
        return ExitCode::Success;
    }

    if args.check_config {
        return handle_check_config(&args);
    }

    if args.check_connection {
        return handle_check_connection(&args).await;
    }

    if args.offline_demo {
        return handle_offline_demo(&args);
    }

    // Default: Run live 13-stage extraction pipeline
    let (_summary, exit_code) = run_pipeline(&args).await;
    exit_code
}

/// Validates configuration syntax and semantics (`--check-config` / `--test`).
///
/// Implements FRD.md §2 UC-01 & SRS.md §23.
fn handle_check_config(args: &CliArgs) -> ExitCode {
    match Config::from_file(&args.config_path) {
        Ok(cfg) => {
            println!(
                "Configuration file '{}' is valid. Database target: {}@{}:{}/{}",
                args.config_path.display(),
                cfg.credentials.user,
                cfg.credentials.host,
                cfg.credentials.port,
                cfg.credentials.sid
            );
            ExitCode::Success
        }
        Err(err) => {
            eprintln!(
                "Configuration error in '{}': {err}",
                args.config_path.display()
            );
            ExitCode::FatalInitFailure
        }
    }
}

/// Tests Oracle database connectivity via `SELECT 1 FROM DUAL` (`--check-connection`).
///
/// Implements FRD.md §2 UC-02.
async fn handle_check_connection(args: &CliArgs) -> ExitCode {
    let config = match Config::from_file(&args.config_path) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!(
                "Configuration error in '{}': {err}",
                args.config_path.display()
            );
            return ExitCode::FatalInitFailure;
        }
    };

    let _ = telemetry::init_default();
    tracing::info!(
        host = %config.credentials.host,
        port = config.credentials.port,
        sid = %config.credentials.sid,
        user = %config.credentials.user,
        "Probing Oracle database connectivity..."
    );

    let pool_cfg = match PoolConfig::new(
        config.credentials.easy_connect_string(),
        &config.credentials.user,
        &config.credentials.password,
    )
    .with_bounds(
        config.credentials.pool_min as usize,
        config.credentials.pool_max as usize,
    ) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("Invalid pool bounds in configuration: {err}");
            return ExitCode::FatalInitFailure;
        }
    };

    if let Err(err) = db::init_pool(&pool_cfg) {
        eprintln!("Failed to initialize Oracle session pool: {err}");
        return ExitCode::FatalInitFailure;
    }

    match db::check_connection().await {
        Ok(()) => {
            println!(
                "Oracle database connectivity check succeeded (SELECT 1 FROM DUAL on {}).",
                config.credentials.easy_connect_string()
            );
            ExitCode::Success
        }
        Err(err) => {
            eprintln!("Oracle database connectivity check failed: {err}");
            ExitCode::FatalInitFailure
        }
    }
}

/// Executes the full offline demonstration pipeline using mock ERP fixtures (`--offline-demo`).
///
/// Generates complete documentation for `INVENTORY_LEDGER`, `PRODUCTS`, `V_INVENTORY_SUMMARY`, `PKG_FINANCE`,
/// `TRG_LEDGER_AUDIT`, and `SYN_PRODUCTS` without requiring an active Oracle connection.
fn handle_offline_demo(args: &CliArgs) -> ExitCode {
    let _ = telemetry::init_default();
    tracing::info!(
        output_dir = %args.output_dir.display(),
        "Starting offline demonstration extraction pipeline..."
    );

    let mut schema = offline::mock_erp_schema();
    schema
        .metadata
        .insert("timestamp".to_string(), current_iso_timestamp());

    let output_dir = &args.output_dir;

    match offline::execute_offline_render(&schema, output_dir) {
        Ok(exec_result) => {
            let mut summary = ExtractionSummary::new();
            summary.record_discovered(schema.total_objects());
            summary.tables = schema.tables.len();
            summary.views = schema.views.len();
            summary.functions = schema.routines.values().filter(|r| r.is_function()).count();
            summary.procedures = schema
                .routines
                .values()
                .filter(|r| r.is_procedure())
                .count();
            summary.packages = schema.packages.len();
            summary.indexes = schema.indexes.len();
            summary.triggers = schema.triggers.len();
            summary.synonyms = schema.synonyms.len();
            summary.extracted = schema.total_objects();

            // Verify rendered layout integrity
            if let Ok(report) = offline::verify_rendered_schema(&exec_result, &schema)
                && !report.is_valid()
            {
                for err_msg in report.errors {
                    summary.record_failure(ObjectError::new(
                        "offline_verify",
                        ObjectType::Table,
                        ObjectKey::new("ERP", "DEMO"),
                        err_msg,
                    ));
                }
            }

            println!();
            summary.print_summary();
            summary.exit_code()
        }
        Err(err) => {
            eprintln!("Offline demonstration rendering failed: {err}");
            ExitCode::FatalInitFailure
        }
    }
}

/// Executes the complete 13-stage documentation extraction pipeline against live Oracle.
///
/// Conforms to FRD §11 & SRS §24:
/// 1. Initialize configuration.
/// 2. Initialize logging / telemetry.
/// 3. Initialize Oracle session pool.
/// 4. Discover objects.
/// 5. Filter objects.
/// 6. Create extraction jobs.
/// 7. Concurrently extract metadata & DDL bounded by `pool_max`.
/// 8. Collect metadata into intermediate domain AST (`SchemaModel`).
/// 9. Build relationship graph (`RelationshipGraph::resolve_model`).
/// 10. Render SQL files.
/// 11. Render Markdown files.
/// 12. Render `schema/README.md` index.
/// 13. Output summary table and resolve exit code.
pub async fn run_pipeline(args: &CliArgs) -> (ExtractionSummary, ExitCode) {
    let mut summary = ExtractionSummary::new();

    // -------------------------------------------------------------------------
    // Stage 1: Initialize Configuration (SRS §5, §6.1; FRD §11 Step 1)
    // -------------------------------------------------------------------------
    let config = match Config::from_file(&args.config_path) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!(
                "Fatal Error (Stage 1): failed to load configuration from '{}': {err}",
                args.config_path.display()
            );
            return (summary, ExitCode::FatalInitFailure);
        }
    };

    // Store in global OnceLock singleton if not already initialized
    let _ = config::init(config.clone());

    // -------------------------------------------------------------------------
    // Stage 2: Initialize Telemetry / Logging (SRS §18; FRD §11 Step 2, §15)
    // -------------------------------------------------------------------------
    let _telemetry_guard = match telemetry::init_default() {
        Ok(guard) => Some(guard),
        Err(err) => {
            eprintln!("Warning: failed to initialize dual tracing subscriber: {err}");
            None
        }
    };

    tracing::info!(
        config_path = %args.config_path.display(),
        output_dir = %args.output_dir.display(),
        "Starting oradoc documentation extraction pipeline..."
    );

    let multi_progress = _telemetry_guard
        .as_ref()
        .map(|g| g.multi_progress.clone())
        .unwrap_or_else(indicatif::MultiProgress::new);
    let presenter = progress::ProgressPresenter::new(multi_progress);
    presenter.header(env!("CARGO_PKG_VERSION"));

    // -------------------------------------------------------------------------
    // Stage 3: Initialize Oracle Session Pool (SRS §6.2, §7, §17; FRD §11 Step 3)
    // -------------------------------------------------------------------------
    let pool_spinner = presenter.stage("Initializing Oracle session pool...");
    let pool_cfg = match PoolConfig::new(
        config.credentials.easy_connect_string(),
        &config.credentials.user,
        &config.credentials.password,
    )
    .with_bounds(
        config.credentials.pool_min as usize,
        config.credentials.pool_max as usize,
    ) {
        Ok(p) => p,
        Err(err) => {
            pool_spinner.finish_and_clear();
            tracing::error!("Fatal Error (Stage 3): invalid session pool configuration: {err}");
            eprintln!("Fatal Error (Stage 3): invalid session pool configuration: {err}");
            return (summary, ExitCode::FatalInitFailure);
        }
    };

    if let Err(err) = db::init_pool(&pool_cfg) {
        pool_spinner.finish_and_clear();
        tracing::error!("Fatal Error (Stage 3): failed to initialize Oracle session pool: {err}");
        eprintln!("Fatal Error (Stage 3): failed to initialize Oracle session pool: {err}");
        return (summary, ExitCode::FatalInitFailure);
    }
    pool_spinner.finish_with_message("Oracle session pool initialized");

    let owner = config.credentials.user.to_ascii_uppercase();

    // -------------------------------------------------------------------------
    // Stage 4: Discover Objects (SRS §9; FRD §11 Step 4, §2 UC-03)
    // -------------------------------------------------------------------------
    let disc_spinner = presenter.stage("Discovering schema objects from ALL_OBJECTS...");
    let discovery_session = match db::acquire_session().await {
        Ok(s) => Arc::new(s),
        Err(err) => {
            disc_spinner.finish_and_clear();
            tracing::error!(
                "Fatal Error (Stage 4): failed to checkout session for discovery: {err}"
            );
            eprintln!("Fatal Error (Stage 4): failed to checkout session for discovery: {err}");
            return (summary, ExitCode::FatalInitFailure);
        }
    };

    let discovered = {
        let sess = Arc::clone(&discovery_session);
        let owner_cloned = owner.clone();
        let extraction_cfg = config.extraction;
        match tokio::task::spawn_blocking(move || {
            repository::discover_objects(&sess, &owner_cloned, &extraction_cfg)
        })
        .await
        {
            Ok(Ok(objs)) => objs,
            Ok(Err(err)) => {
                disc_spinner.finish_and_clear();
                tracing::error!("Fatal Error (Stage 4): object discovery query failed: {err}");
                eprintln!("Fatal Error (Stage 4): object discovery query failed: {err}");
                return (summary, ExitCode::FatalInitFailure);
            }
            Err(join_err) => {
                disc_spinner.finish_and_clear();
                tracing::error!("Fatal Error (Stage 4): object discovery task failed: {join_err}");
                eprintln!("Fatal Error (Stage 4): object discovery task failed: {join_err}");
                return (summary, ExitCode::FatalInitFailure);
            }
        }
    };
    disc_spinner.finish_with_message(format!("Discovered {} objects", discovered.len()));

    // -------------------------------------------------------------------------
    // Stage 5: Filter Objects (SRS §5.1; FRD §6, §11 Step 5)
    // -------------------------------------------------------------------------
    let (accepted_jobs, skipped) = repository::filter_discovery(discovered, &config.filter);

    let total_discovered = accepted_jobs.len() + skipped.len();
    summary.record_discovered(total_discovered);
    summary.record_skipped_n(skipped.len());

    tracing::info!(
        discovered = total_discovered,
        accepted = accepted_jobs.len(),
        skipped = skipped.len(),
        "Discovery filtering completed."
    );

    // -------------------------------------------------------------------------
    // Stage 6: Create Extraction Jobs (FRD §11 Step 6)
    // -------------------------------------------------------------------------
    let mut table_names = Vec::new();
    let mut view_names = Vec::new();
    let mut routine_names = Vec::new();
    let mut package_names = Vec::new();
    let mut index_names = Vec::new();
    let mut trigger_names = Vec::new();
    let mut synonym_names = Vec::new();

    for job in &accepted_jobs {
        let name = job.object.key.name.clone();
        match job.object.object_type {
            ObjectType::Table => table_names.push(name),
            ObjectType::View => view_names.push(name),
            ObjectType::Function | ObjectType::Procedure => routine_names.push(name),
            ObjectType::Package => package_names.push(name),
            ObjectType::Index => index_names.push(name),
            ObjectType::Trigger => trigger_names.push(name),
            ObjectType::Synonym => synonym_names.push(name),
            _ => {}
        }
    }

    // -------------------------------------------------------------------------
    // Stage 8: Collect Metadata in Bulk into AST (SRS §9, §11; FRD §4, §11 Step 8)
    // -------------------------------------------------------------------------
    let mut schema_model = SchemaModel::new();
    schema_model
        .metadata
        .insert("source".to_string(), config.credentials.sid.clone());
    schema_model
        .metadata
        .insert("owner".to_string(), owner.clone());
    schema_model
        .metadata
        .insert("timestamp".to_string(), current_iso_timestamp());

    // 8a. Tables & Constraints
    if config.extraction.get_tables && !table_names.is_empty() {
        let sp = presenter.stage("Fetching tables metadata...");
        let sess = Arc::clone(&discovery_session);
        let owner_cloned = owner.clone();
        let res = tokio::task::spawn_blocking(move || {
            let refs: Vec<&str> = table_names.iter().map(String::as_str).collect();
            let mut tables = repository::fetch_tables(&sess, &owner_cloned, Some(&refs))?;
            if let Ok(cons) = repository::fetch_constraints(&sess, &owner_cloned, Some(&refs)) {
                attach_constraints_to_tables(&mut tables, cons);
            }
            Ok::<_, anyhow::Error>(tables)
        })
        .await
        .map_err(|e| anyhow::anyhow!("tables metadata task failed: {e}"))
        .and_then(|r| r);

        match res {
            Ok(tables) => {
                schema_model.tables = tables;
                sp.finish_with_message("Tables metadata fetched");
            }
            Err(err) => {
                sp.finish_and_clear();
                tracing::error!("Error fetching tables metadata: {err}");
                summary.record_failure(ObjectError::with_oracle_op(
                    "fetch_tables_metadata",
                    ObjectType::Table,
                    ObjectKey::new(&owner, "ALL_TABLES"),
                    "ALL_TABLES",
                    err.to_string(),
                ));
            }
        }
    }

    // 8b. Views
    if config.extraction.get_views && !view_names.is_empty() {
        let sp = presenter.stage("Fetching views metadata...");
        let sess = Arc::clone(&discovery_session);
        let owner_cloned = owner.clone();
        let res = tokio::task::spawn_blocking(move || {
            let refs: Vec<&str> = view_names.iter().map(String::as_str).collect();
            repository::fetch_views(&sess, &owner_cloned, Some(&refs))
        })
        .await
        .map_err(|e| anyhow::anyhow!("views metadata task failed: {e}"))
        .and_then(|r| r);

        match res {
            Ok(views) => {
                schema_model.views = views;
                sp.finish_with_message("Views metadata fetched");
            }
            Err(err) => {
                sp.finish_and_clear();
                tracing::error!("Error fetching views metadata: {err}");
                summary.record_failure(ObjectError::with_oracle_op(
                    "fetch_views_metadata",
                    ObjectType::View,
                    ObjectKey::new(&owner, "ALL_VIEWS"),
                    "ALL_VIEWS",
                    err.to_string(),
                ));
            }
        }
    }

    // 8c. Routines (Functions & Procedures)
    if (config.extraction.get_functions || config.extraction.get_procedures)
        && !routine_names.is_empty()
    {
        let sp = presenter.stage("Fetching routines metadata...");
        let sess = Arc::clone(&discovery_session);
        let owner_cloned = owner.clone();
        let res = tokio::task::spawn_blocking(move || {
            let refs: Vec<&str> = routine_names.iter().map(String::as_str).collect();
            repository::fetch_routines(&sess, &owner_cloned, Some(&refs))
        })
        .await
        .map_err(|e| anyhow::anyhow!("routines metadata task failed: {e}"))
        .and_then(|r| r);

        match res {
            Ok(routines) => {
                schema_model.routines = routines;
                sp.finish_with_message("Routines metadata fetched");
            }
            Err(err) => {
                sp.finish_and_clear();
                tracing::error!("Error fetching routines metadata: {err}");
                summary.record_failure(ObjectError::with_oracle_op(
                    "fetch_routines_metadata",
                    ObjectType::Procedure,
                    ObjectKey::new(&owner, "ALL_PROCEDURES"),
                    "ALL_PROCEDURES",
                    err.to_string(),
                ));
            }
        }
    }

    // 8d. Packages
    if config.extraction.get_packages && !package_names.is_empty() {
        let sp = presenter.stage("Fetching packages metadata...");
        let sess = Arc::clone(&discovery_session);
        let owner_cloned = owner.clone();
        let res = tokio::task::spawn_blocking(move || {
            let refs: Vec<&str> = package_names.iter().map(String::as_str).collect();
            repository::fetch_packages(&sess, &owner_cloned, Some(&refs))
        })
        .await
        .map_err(|e| anyhow::anyhow!("packages metadata task failed: {e}"))
        .and_then(|r| r);

        match res {
            Ok(pkgs) => {
                schema_model.packages = pkgs;
                sp.finish_with_message("Packages metadata fetched");
            }
            Err(err) => {
                sp.finish_and_clear();
                tracing::error!("Error fetching packages metadata: {err}");
                summary.record_failure(ObjectError::with_oracle_op(
                    "fetch_packages_metadata",
                    ObjectType::Package,
                    ObjectKey::new(&owner, "ALL_OBJECTS"),
                    "ALL_OBJECTS",
                    err.to_string(),
                ));
            }
        }
    }

    // 8e. Indexes
    if config.extraction.get_indexes && !index_names.is_empty() {
        let sp = presenter.stage("Fetching indexes metadata...");
        let sess = Arc::clone(&discovery_session);
        let owner_cloned = owner.clone();
        let res = tokio::task::spawn_blocking(move || {
            let refs: Vec<&str> = index_names.iter().map(String::as_str).collect();
            repository::fetch_indexes(&sess, &owner_cloned, Some(&refs))
        })
        .await
        .map_err(|e| anyhow::anyhow!("indexes metadata task failed: {e}"))
        .and_then(|r| r);

        match res {
            Ok(idxs) => {
                schema_model.indexes = idxs;
                sp.finish_with_message("Indexes metadata fetched");
            }
            Err(err) => {
                sp.finish_and_clear();
                tracing::error!("Error fetching indexes metadata: {err}");
                summary.record_failure(ObjectError::with_oracle_op(
                    "fetch_indexes_metadata",
                    ObjectType::Index,
                    ObjectKey::new(&owner, "ALL_INDEXES"),
                    "ALL_INDEXES",
                    err.to_string(),
                ));
            }
        }
    }

    // 8f. Triggers
    if config.extraction.get_triggers && !trigger_names.is_empty() {
        let sp = presenter.stage("Fetching triggers metadata...");
        let sess = Arc::clone(&discovery_session);
        let owner_cloned = owner.clone();
        let res = tokio::task::spawn_blocking(move || {
            let refs: Vec<&str> = trigger_names.iter().map(String::as_str).collect();
            repository::fetch_triggers(&sess, &owner_cloned, Some(&refs))
        })
        .await
        .map_err(|e| anyhow::anyhow!("triggers metadata task failed: {e}"))
        .and_then(|r| r);

        match res {
            Ok(trgs) => {
                schema_model.triggers = trgs;
                sp.finish_with_message("Triggers metadata fetched");
            }
            Err(err) => {
                sp.finish_and_clear();
                tracing::error!("Error fetching triggers metadata: {err}");
                summary.record_failure(ObjectError::with_oracle_op(
                    "fetch_triggers_metadata",
                    ObjectType::Trigger,
                    ObjectKey::new(&owner, "ALL_TRIGGERS"),
                    "ALL_TRIGGERS",
                    err.to_string(),
                ));
            }
        }
    }

    // 8g. Synonyms
    if config.extraction.get_synonyms && !synonym_names.is_empty() {
        let sp = presenter.stage("Fetching synonyms metadata...");
        let sess = Arc::clone(&discovery_session);
        let owner_cloned = owner.clone();
        let res = tokio::task::spawn_blocking(move || {
            let refs: Vec<&str> = synonym_names.iter().map(String::as_str).collect();
            repository::fetch_synonyms(&sess, &owner_cloned, false, Some(&refs))
        })
        .await
        .map_err(|e| anyhow::anyhow!("synonyms metadata task failed: {e}"))
        .and_then(|r| r);

        match res {
            Ok(syns) => {
                schema_model.synonyms = syns;
                sp.finish_with_message("Synonyms metadata fetched");
            }
            Err(err) => {
                sp.finish_and_clear();
                tracing::error!("Error fetching synonyms metadata: {err}");
                summary.record_failure(ObjectError::with_oracle_op(
                    "fetch_synonyms_metadata",
                    ObjectType::Synonym,
                    ObjectKey::new(&owner, "ALL_SYNONYMS"),
                    "ALL_SYNONYMS",
                    err.to_string(),
                ));
            }
        }
    }

    // 8h. Structural Dependencies
    let sp_deps = presenter.stage("Fetching dependencies...");
    let deps_res = {
        let sess = Arc::clone(&discovery_session);
        let owner_cloned = owner.clone();
        tokio::task::spawn_blocking(move || {
            repository::fetch_dependencies(&sess, &owner_cloned, None)
        })
        .await
        .map_err(|e| anyhow::anyhow!("dependencies metadata task failed: {e}"))
        .and_then(|r| r)
    };
    if let Ok(deps) = deps_res {
        attach_dependencies_to_all(
            &mut schema_model.tables,
            &mut schema_model.views,
            &mut schema_model.routines,
            &mut schema_model.packages,
            &mut schema_model.triggers,
            &deps,
        );
        sp_deps.finish_with_message("Dependencies fetched");
    } else {
        sp_deps.finish_and_clear();
    }

    // Release discovery session back to pool before starting concurrent DDL tasks
    drop(discovery_session);

    // -------------------------------------------------------------------------
    // Stage 7: Concurrently Extract DDL Bounded by Semaphore (SRS §17; FRD §12, §11 Step 7)
    // -------------------------------------------------------------------------
    tracing::info!(
        jobs_count = accepted_jobs.len(),
        "Starting concurrent DDL extraction across active sessions..."
    );

    let ddl_pb = presenter.start_ddl(accepted_jobs.len() as u64);

    let mut join_set = tokio::task::JoinSet::new();

    for job in accepted_jobs {
        join_set.spawn(async move {
            let key = job.object.key.clone();
            let obj_type = job.object.object_type;

            let ddl_outcome: anyhow::Result<DdlResult> = async {
                let session = db::acquire_session().await?;
                tokio::task::spawn_blocking(move || {
                    let _ = repository::setup_session_transforms(&session);

                    match obj_type {
                        ObjectType::Package => {
                            let spec = repository::fetch_package_spec_ddl(
                                &session,
                                &key.owner,
                                &key.name,
                            )?;
                            let body = repository::fetch_package_body_ddl(
                                &session,
                                &key.owner,
                                &key.name,
                            )?;
                            Ok(DdlResult::Package { spec, body })
                        }
                        _ => {
                            let ddl = repository::fetch_object_ddl(
                                &session,
                                obj_type,
                                &key.owner,
                                &key.name,
                            )?;
                            Ok(DdlResult::Single(ddl))
                        }
                    }
                })
                .await
                .map_err(|e| anyhow::anyhow!("DDL extraction task panicked or was cancelled: {e}"))?
            }
            .await;

            (job, ddl_outcome)
        });
    }

    // Process extraction results as tasks finish
    while let Some(res) = join_set.join_next().await {
        match res {
            Ok((job, Ok(ddl_result))) => {
                ddl_pb.update(&job.object);
                let key = &job.object.key;
                match ddl_result {
                    DdlResult::Single(ddl_opt) => match job.object.object_type {
                        ObjectType::Table => {
                            if let Some(tbl) = schema_model.tables.get_mut(key) {
                                tbl.ddl = ddl_opt;
                            } else {
                                let mut tbl = Table::new(key.clone());
                                tbl.ddl = ddl_opt;
                                schema_model.tables.insert(key.clone(), tbl);
                            }
                        }
                        ObjectType::View => {
                            if let Some(v) = schema_model.views.get_mut(key) {
                                v.ddl = ddl_opt;
                            } else {
                                let mut v = Table::view(key.clone());
                                v.ddl = ddl_opt;
                                schema_model.views.insert(key.clone(), v);
                            }
                        }
                        ObjectType::Function | ObjectType::Procedure => {
                            if let Some(r) = schema_model.routines.get_mut(key) {
                                r.ddl = ddl_opt;
                            } else {
                                let mut r = if job.object.object_type == ObjectType::Function {
                                    Routine::function(key.clone(), None)
                                } else {
                                    Routine::procedure(key.clone())
                                };
                                r.ddl = ddl_opt;
                                schema_model.routines.insert(key.clone(), r);
                            }
                        }
                        ObjectType::Index => {
                            if let Some(idx) = schema_model.indexes.get_mut(key) {
                                idx.ddl = ddl_opt;
                            } else {
                                let mut idx = Index::new(
                                    key.clone(),
                                    ObjectKey::new(&key.owner, "UNKNOWN"),
                                    "NORMAL",
                                    false,
                                );
                                idx.ddl = ddl_opt;
                                schema_model.indexes.insert(key.clone(), idx);
                            }
                        }
                        ObjectType::Trigger => {
                            if let Some(trg) = schema_model.triggers.get_mut(key) {
                                trg.ddl = ddl_opt;
                            } else {
                                let mut trg = Trigger::new(key.clone(), None, "UNKNOWN", "UNKNOWN");
                                trg.ddl = ddl_opt;
                                schema_model.triggers.insert(key.clone(), trg);
                            }
                        }
                        ObjectType::Synonym => {
                            if let Some(syn) = schema_model.synonyms.get_mut(key) {
                                syn.ddl = ddl_opt;
                            } else {
                                let mut syn = Synonym::new(
                                    key.clone(),
                                    ObjectKey::new(&key.owner, "UNKNOWN"),
                                );
                                syn.ddl = ddl_opt;
                                schema_model.synonyms.insert(key.clone(), syn);
                            }
                        }
                        _ => {}
                    },
                    DdlResult::Package { spec, body } => {
                        if let Some(pkg) = schema_model.packages.get_mut(key) {
                            pkg.spec_ddl = spec;
                            pkg.body_ddl = body;
                        } else {
                            let mut pkg = Package::new(key.clone());
                            pkg.spec_ddl = spec;
                            pkg.body_ddl = body;
                            schema_model.packages.insert(key.clone(), pkg);
                        }
                    }
                }
                summary.record_extracted(job.object.object_type);
            }
            Ok((job, Err(err))) => {
                ddl_pb.update(&job.object);
                tracing::error!(
                    schema = %job.object.key.owner,
                    object = %job.object.key.name,
                    object_type = %job.object.object_type,
                    error = %err,
                    "Failed to extract DDL for object"
                );
                summary.record_failure(ObjectError::with_oracle_op(
                    "extract_ddl",
                    job.object.object_type,
                    job.object.key.clone(),
                    "DBMS_METADATA.GET_DDL",
                    err.to_string(),
                ));
            }
            Err(join_err) => {
                tracing::error!(error = %join_err, "Extraction task panicked or was cancelled");
            }
        }
    }
    ddl_pb.finish("DDL extraction complete");

    // -------------------------------------------------------------------------
    // Stage 9: Build Relationship Graph (SRS §12; FRD §11 Step 9, §2 UC-06)
    // -------------------------------------------------------------------------
    tracing::info!("Resolving directed relationship graph across extracted AST...");
    let _graph = RelationshipGraph::resolve_model(&mut schema_model);

    // -------------------------------------------------------------------------
    // Stage 10, 11, 12: Render Filesystem Output (SRS §13, §14, §15; FRD §8, §9, §10)
    // -------------------------------------------------------------------------
    let render_sp = presenter.stage("Rendering schema documentation artifacts...");
    tracing::info!(
        output_dir = %args.output_dir.display(),
        "Rendering schema documentation artifacts..."
    );

    // Ensure output root directory exists and is guarded against path traversal
    let _guard = FsGuard::new(&args.output_dir);
    if let Err(err) = std::fs::create_dir_all(&args.output_dir) {
        tracing::error!("Failed to create output root directory: {err}");
        summary.record_failure(ObjectError::new(
            "create_output_dir",
            ObjectType::Table,
            ObjectKey::new(&owner, "ROOT"),
            err.to_string(),
        ));
    } else {
        match render::render_schema_model_to_dir(&schema_model, &args.output_dir) {
            Ok(render_summary) => {
                render_sp.finish_with_message("Schema documentation successfully rendered");
                tracing::info!(
                    files_written = render_summary.files_written,
                    relationships = render_summary.relationships_count,
                    "All schema artifacts successfully rendered to disk."
                );
            }
            Err(render_err) => {
                render_sp.finish_and_clear();
                tracing::error!("Output rendering failed: {render_err}");
                summary.record_failure(ObjectError::new(
                    "render_schema",
                    ObjectType::Table,
                    ObjectKey::new(&owner, "SCHEMA"),
                    render_err.to_string(),
                ));
            }
        }
    }

    // -------------------------------------------------------------------------
    // Stage 13: Report Summary & Exit Code (FRD §11 Step 13, §14; SRS §18, §19)
    // -------------------------------------------------------------------------
    println!();
    summary.print_summary();
    let exit_code = summary.exit_code();

    (summary, exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_current_iso_timestamp_format() {
        let ts = current_iso_timestamp();
        assert_eq!(ts.len(), 20); // YYYY-MM-DDTHH:MM:SSZ
        assert_eq!(&ts[10..11], "T");
        assert_eq!(&ts[19..20], "Z");
        assert_eq!(&ts[4..5], "-");
        assert_eq!(&ts[7..8], "-");
        assert_eq!(&ts[13..14], ":");
        assert_eq!(&ts[16..17], ":");
    }

    #[test]
    fn test_handle_check_config_valid() {
        let dir = tempdir().unwrap();
        let cfg_path = dir.path().join("oradoc.toml");
        let toml_content = r#"
[credentials]
user = "TEST_USER"
password = "TEST_PASSWORD"
host = "localhost"
port = 1521
sid = "xe"
pool_min = 1
pool_max = 5
"#;
        fs::write(&cfg_path, toml_content).unwrap();

        let args = CliArgs {
            config_path: cfg_path,
            check_config: true,
            ..Default::default()
        };

        let code = handle_check_config(&args);
        assert_eq!(code, ExitCode::Success);
    }

    #[test]
    fn test_handle_check_config_invalid() {
        let dir = tempdir().unwrap();
        let cfg_path = dir.path().join("invalid.toml");
        // pool_min > pool_max violates business validation rule
        let toml_content = r#"
[credentials]
user = "TEST_USER"
password = "TEST_PASSWORD"
host = "localhost"
port = 1521
sid = "xe"
pool_min = 10
pool_max = 2
"#;
        fs::write(&cfg_path, toml_content).unwrap();

        let args = CliArgs {
            config_path: cfg_path,
            check_config: true,
            ..Default::default()
        };

        let code = handle_check_config(&args);
        assert_eq!(code, ExitCode::FatalInitFailure);
    }

    #[test]
    fn test_handle_offline_demo_end_to_end() {
        let dir = tempdir().unwrap();
        let out_dir = dir.path().join("demo_schema");

        let args = CliArgs {
            offline_demo: true,
            output_dir: out_dir.clone(),
            ..Default::default()
        };

        let code = handle_offline_demo(&args);
        assert_eq!(code, ExitCode::Success);

        // Verify generated filesystem artifacts
        let readme_path = out_dir.join("README.md");
        assert!(
            readme_path.exists(),
            "schema/README.md must exist after demo"
        );

        let table_sql = out_dir.join("tables").join("INVENTORY_LEDGER").join("table.sql");
        assert!(table_sql.exists(), "INVENTORY_LEDGER/table.sql must exist");

        let table_md = out_dir.join("tables").join("INVENTORY_LEDGER").join("table.md");
        assert!(table_md.exists(), "INVENTORY_LEDGER/table.md must exist");

        let rel_md = out_dir
            .join("tables")
            .join("INVENTORY_LEDGER")
            .join("relationships")
            .join("PRODUCTS.md");
        assert!(rel_md.exists(), "INVENTORY_LEDGER -> PRODUCTS.md must exist");

        // Verify strict Unix LF line endings
        let content = fs::read(&table_sql).unwrap();
        assert!(!content.contains(&b'\r'), "Files must have LF line endings");
    }
}
