//! Oracle PL/SQL catalog repository querying `ALL_SOURCE`, `ALL_PROCEDURES`, and `ALL_ARGUMENTS`.
//!
//! Ref: SRS.md §9, §10, §11; FRD.md §3.3, §3.4, §3.5, §4.
//! Enforces deterministic ordering on all dictionary queries.
//! Handles stored functions, procedures, and PL/SQL package subprograms.

use std::collections::BTreeMap;
use sibyl::Session;

use crate::model::package::Package;
use crate::model::routine::{ParameterMode, Routine, RoutineParameter};
use crate::model::ObjectKey;

/// Fetches standalone functions and procedures owned by `owner`.
///
/// Queries `ALL_OBJECTS` and `ALL_ARGUMENTS` in bulk with deterministic `ORDER BY`.
pub async fn fetch_routines(
    session: &Session<'_>,
    owner: &str,
    routine_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Routine>> {
    let owner_upper = owner.trim().to_ascii_uppercase();
    tracing::info!(owner = %owner_upper, "Fetching routines (functions/procedures) from Oracle catalog...");

    // 1. Fetch routine objects
    let mut routines = fetch_routine_headers(session, &owner_upper, routine_filter).await?;
    if routines.is_empty() {
        return Ok(routines);
    }

    // 2. Fetch parameters and return types
    attach_routine_parameters(session, &owner_upper, &mut routines, routine_filter).await?;

    tracing::info!(
        owner = %owner_upper,
        routines_count = routines.len(),
        "Routines extraction completed successfully."
    );

    Ok(routines)
}

/// Fetches PL/SQL packages owned by `owner`.
///
/// Queries `ALL_OBJECTS` and `ALL_PROCEDURES` in bulk with deterministic `ORDER BY`.
pub async fn fetch_packages(
    session: &Session<'_>,
    owner: &str,
    package_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Package>> {
    let owner_upper = owner.trim().to_ascii_uppercase();
    tracing::info!(owner = %owner_upper, "Fetching packages from Oracle catalog...");

    let mut sql = String::from(
        "SELECT \
            OWNER, \
            OBJECT_NAME, \
            STATUS \
         FROM ALL_OBJECTS \
         WHERE OWNER = :owner \
           AND OBJECT_TYPE = 'PACKAGE' \
           AND OBJECT_NAME NOT LIKE 'BIN$%' "
    );

    if let Some(names) = package_filter
        && !names.is_empty()
    {
        let in_list = names
            .iter()
            .map(|n| format!("'{}'", n.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("  AND OBJECT_NAME IN ({in_list}) "));
    }

    sql.push_str("ORDER BY OBJECT_NAME ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_OBJECTS packages query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_OBJECTS packages query: {e}"))?;

    let mut packages = BTreeMap::new();

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch package row: {e}"))? {
        let pkg_owner: String = row.get(0)?;
        let pkg_name: String = row.get(1)?;
        let status: Option<String> = row.get(2).ok();

        let key = ObjectKey::new(pkg_owner, pkg_name);
        let mut pkg = Package::new(key.clone());
        pkg.status_spec = status;
        packages.insert(key, pkg);
    }

    if packages.is_empty() {
        return Ok(packages);
    }

    // Attach subprograms from ALL_PROCEDURES
    attach_package_subprograms(session, &owner_upper, &mut packages).await?;

    tracing::info!(
        owner = %owner_upper,
        packages_count = packages.len(),
        "Package extraction completed successfully."
    );

    Ok(packages)
}

/// Fetches PL/SQL source code text from `ALL_SOURCE` with deterministic `ORDER BY LINE ASC`.
pub async fn fetch_source(
    session: &Session<'_>,
    owner: &str,
    name: &str,
    object_type: &str,
) -> anyhow::Result<String> {
    let sql = "SELECT TEXT \
         FROM ALL_SOURCE \
         WHERE OWNER = :owner \
           AND NAME = :name \
           AND TYPE = :obj_type \
         ORDER BY LINE ASC";

    let stmt = session
        .prepare(sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_SOURCE query: {e}"))?;

    let rows = stmt
        .query((owner, name, object_type))
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_SOURCE query: {e}"))?;

    let mut source = String::new();

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch ALL_SOURCE row: {e}"))? {
        let line_text: String = row.get(0)?;
        source.push_str(&line_text);
    }

    Ok(source)
}

/// Helper querying `ALL_OBJECTS` for functions and procedures.
async fn fetch_routine_headers(
    session: &Session<'_>,
    owner: &str,
    routine_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Routine>> {
    let mut sql = String::from(
        "SELECT \
            OWNER, \
            OBJECT_NAME, \
            OBJECT_TYPE, \
            STATUS \
         FROM ALL_OBJECTS \
         WHERE OWNER = :owner \
           AND OBJECT_TYPE IN ('FUNCTION', 'PROCEDURE') \
           AND OBJECT_NAME NOT LIKE 'BIN$%' "
    );

    if let Some(names) = routine_filter
        && !names.is_empty()
    {
        let in_list = names
            .iter()
            .map(|n| format!("'{}'", n.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("  AND OBJECT_NAME IN ({in_list}) "));
    }

    sql.push_str("ORDER BY OBJECT_NAME ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_OBJECTS routines query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_OBJECTS routines query: {e}"))?;

    let mut routines = BTreeMap::new();

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch routine row: {e}"))? {
        let r_owner: String = row.get(0)?;
        let r_name: String = row.get(1)?;
        let r_type: String = row.get(2)?;
        let status: Option<String> = row.get(3).ok();

        let key = ObjectKey::new(r_owner, r_name);
        let mut routine = if r_type.eq_ignore_ascii_case("FUNCTION") {
            Routine::function(key.clone(), None)
        } else {
            Routine::procedure(key.clone())
        };
        routine.status = status;

        routines.insert(key, routine);
    }

    Ok(routines)
}

/// Bulk queries `ALL_ARGUMENTS` to attach arguments and function return types.
async fn attach_routine_parameters(
    session: &Session<'_>,
    owner: &str,
    routines: &mut BTreeMap<ObjectKey, Routine>,
    routine_filter: Option<&[&str]>,
) -> anyhow::Result<()> {
    let mut sql = String::from(
        "SELECT \
            OWNER, \
            OBJECT_NAME, \
            ARGUMENT_NAME, \
            POSITION, \
            DATA_TYPE, \
            IN_OUT, \
            DEFAULT_VALUE \
         FROM ALL_ARGUMENTS \
         WHERE OWNER = :owner \
           AND PACKAGE_NAME IS NULL \
           AND DATA_LEVEL = 0 "
    );

    if let Some(names) = routine_filter
        && !names.is_empty()
    {
        let in_list = names
            .iter()
            .map(|n| format!("'{}'", n.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("  AND OBJECT_NAME IN ({in_list}) "));
    }

    sql.push_str("ORDER BY OBJECT_NAME ASC, SEQUENCE ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_ARGUMENTS query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_ARGUMENTS query: {e}"))?;

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch ALL_ARGUMENTS row: {e}"))? {
        let r_owner: String = row.get(0)?;
        let r_name: String = row.get(1)?;
        let arg_name: Option<String> = row.get(2).ok().flatten();
        let position: u32 = row.get(3).unwrap_or(0);
        let data_type: String = row.get(4).unwrap_or_else(|_| "UNKNOWN".to_string());
        let in_out: String = row.get(5).unwrap_or_else(|_| "IN".to_string());
        let default_val: Option<String> = row.get(6).ok().flatten();

        let key = ObjectKey::new(r_owner, r_name);
        if let Some(routine) = routines.get_mut(&key) {
            if position == 0 && arg_name.is_none() {
                // Return type for function
                routine.return_type = Some(data_type);
            } else if let Some(name) = arg_name {
                let mode = match in_out.trim().to_ascii_uppercase().as_str() {
                    "OUT" => ParameterMode::Out,
                    "IN/OUT" | "IN OUT" => ParameterMode::InOut,
                    _ => ParameterMode::In,
                };
                routine.parameters.push(RoutineParameter {
                    name,
                    position,
                    data_type,
                    in_out: mode,
                    default_value: default_val,
                });
            }
        }
    }

    Ok(())
}

/// Bulk queries `ALL_PROCEDURES` to discover subprograms defined in packages.
async fn attach_package_subprograms(
    session: &Session<'_>,
    owner: &str,
    packages: &mut BTreeMap<ObjectKey, Package>,
) -> anyhow::Result<()> {
    let sql = "SELECT \
            OWNER, \
            OBJECT_NAME, \
            PROCEDURE_NAME \
         FROM ALL_PROCEDURES \
         WHERE OWNER = :owner \
           AND OBJECT_TYPE = 'PACKAGE' \
           AND PROCEDURE_NAME IS NOT NULL \
         ORDER BY OBJECT_NAME ASC, PROCEDURE_NAME ASC";

    let stmt = session
        .prepare(sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_PROCEDURES query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_PROCEDURES query: {e}"))?;

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch package subprogram: {e}"))? {
        let pkg_owner: String = row.get(0)?;
        let pkg_name: String = row.get(1)?;
        let subprogram: String = row.get(2)?;

        let key = ObjectKey::new(pkg_owner, pkg_name);
        if let Some(pkg) = packages.get_mut(&key) {
            pkg.subprograms.push(subprogram);
        }
    }

    Ok(())
}
