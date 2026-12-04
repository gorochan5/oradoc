//! Deterministic output rendering pipeline for Oracle database schemas.
//!
//! Provides production-ready renderers for raw DDL SQL files, atomic relationship
//! Markdown files, structural Markdown documentation across all supported Oracle object
//! families, and the top-level schema README index.
//!
//! Submodules:
//! - [`sql`]: Pure raw DDL rendering with standard headers and Unix LF line endings.
//! - [`markdown`]: Structural Markdown documentation for tables, views, code units, etc.
//! - [`relationship`]: Atomic Markdown documents representing physical and dependency links.
//! - [`readme`]: Top-level schema index (`schema/README.md`) with extraction metadata and counts.
//!
//! Required evidence:
//! - SRS.md §8 (Object Families)
//! - SRS.md §13 (Output Layout)
//! - SRS.md §14 (Generated Markdown)
//! - SRS.md §15 (README / Index Generation)
//! - SRS.md §21 (Determinism Requirements)
//! - FRD.md §7 (Filesystem Naming & Collision Detection)
//! - FRD.md §8 (Rendering Rules: SQL & Markdown)
//! - FRD.md §9 (Relationship Document Format)
//! - FRD.md §10 (Top-Level Index)
//! - FRD.md §20 (Agent-Oriented Requirements)

pub mod markdown;
pub mod readme;
pub mod relationship;
pub mod sql;

pub use markdown::*;
pub use readme::*;
pub use relationship::*;
pub use sql::*;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

// -----------------------------------------------------------------------------
// Errors & Collision Handling (FRD §7)
// -----------------------------------------------------------------------------

/// Errors that can occur during rendering and filesystem output generation.
#[derive(Debug)]
pub enum RenderError {
    /// A collision was detected where distinct Oracle identifiers mapped to the same output path.
    Collision {
        first_identifier: String,
        second_identifier: String,
        colliding_path: String,
    },
    /// An identifier was empty or could not be safely sanitized.
    InvalidIdentifier(String),
    /// Standard I/O error during directory creation or file writing.
    Io(std::io::Error),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Collision {
                first_identifier,
                second_identifier,
                colliding_path,
            } => write!(
                f,
                "Filename collision detected: '{first_identifier}' and '{second_identifier}' both map to '{colliding_path}'"
            ),
            Self::InvalidIdentifier(id) => write!(f, "Invalid Oracle identifier for filesystem mapping: '{id}'"),
            Self::Io(err) => write!(f, "I/O error during rendering: {err}"),
        }
    }
}

impl std::error::Error for RenderError {}

impl From<std::io::Error> for RenderError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

/// Tracks sanitized filesystem paths to prevent silent overwrites or collisions (FRD §7).
#[derive(Debug, Default)]
pub struct CollisionDetector {
    /// Maps normalized (lowercase) relative path strings to their original Oracle identifier.
    seen: HashMap<String, String>,
}

impl CollisionDetector {
    /// Creates a new collision detector.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an identifier for a given relative path.
    ///
    /// Returns `Err(RenderError::Collision)` if a distinct identifier has already
    /// been mapped to the same path (case-insensitive for OS compatibility).
    pub fn register(&mut self, identifier: &str, relative_path: &Path) -> Result<(), RenderError> {
        let normalized_key = relative_path.to_string_lossy().replace('\\', "/").to_lowercase();
        if let Some(existing) = self.seen.get(&normalized_key) {
            if existing != identifier {
                return Err(RenderError::Collision {
                    first_identifier: existing.clone(),
                    second_identifier: identifier.to_string(),
                    colliding_path: relative_path.to_string_lossy().to_string(),
                });
            }
        } else {
            self.seen.insert(normalized_key, identifier.to_string());
        }
        Ok(())
    }
}

/// Sanitizes an Oracle identifier for safe and deterministic filesystem naming (FRD §7).
///
/// Rules:
/// - Strips quotes (`"`) from quoted identifiers.
/// - Replaces filesystem-prohibited characters (`/`, `\`, `:`, `*`, `?`, `"`, `<`, `>`, `|`, control chars) with `_`.
/// - Prevents path traversal (e.g. `.` or `..`).
/// - Strips trailing dots or spaces which are invalid on Windows filesystems.
/// - Prefixes Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`-`COM9`, `LPT1`-`LPT9`) with `_`.
pub fn sanitize_identifier(ident: &str) -> Result<String, RenderError> {
    let unquoted = ident.trim().trim_matches('"');
    if unquoted.is_empty() {
        return Err(RenderError::InvalidIdentifier(ident.to_string()));
    }

    // Path traversal check
    if unquoted == "." || unquoted == ".." {
        return Err(RenderError::InvalidIdentifier(ident.to_string()));
    }

    let mut sanitized = String::with_capacity(unquoted.len());
    for c in unquoted.chars() {
        match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => sanitized.push('_'),
            c if c.is_control() => sanitized.push('_'),
            c => sanitized.push(c),
        }
    }

    // Trim trailing spaces and dots (invalid on Windows)
    let trimmed = sanitized.trim_end_matches([' ', '.']).to_string();
    if trimmed.is_empty() {
        return Err(RenderError::InvalidIdentifier(ident.to_string()));
    }

    // Windows reserved device names
    let upper = trimmed.to_ascii_uppercase();
    let is_reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );

    if is_reserved {
        Ok(format!("_{trimmed}"))
    } else {
        Ok(trimmed)
    }
}

// -----------------------------------------------------------------------------
// Unified Schema Extraction Model
// -----------------------------------------------------------------------------

/// Item holding table metadata, raw DDL, and its relationships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableItem {
    pub doc: TableDoc,
    pub ddl: String,
    pub relationships: Vec<Relationship>,
}

/// Item holding view metadata, raw DDL, and its relationships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewItem {
    pub doc: ViewDoc,
    pub ddl: String,
    pub relationships: Vec<Relationship>,
}

/// Item holding function metadata, raw DDL, and its relationships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionItem {
    pub doc: FunctionDoc,
    pub ddl: String,
    pub relationships: Vec<Relationship>,
}

/// Item holding procedure metadata, raw DDL, and its relationships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcedureItem {
    pub doc: ProcedureDoc,
    pub ddl: String,
    pub relationships: Vec<Relationship>,
}

/// Item holding package metadata, specification DDL, optional body DDL, and relationships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageItem {
    pub doc: PackageDoc,
    pub spec_ddl: String,
    pub body_ddl: Option<String>,
    pub relationships: Vec<Relationship>,
}

/// Item holding index metadata, raw DDL, and its relationships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexItem {
    pub doc: IndexDoc,
    pub ddl: String,
    pub relationships: Vec<Relationship>,
}

/// Item holding trigger metadata, raw DDL, and its relationships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerItem {
    pub doc: TriggerDoc,
    pub ddl: String,
    pub relationships: Vec<Relationship>,
}

/// Item holding synonym metadata, raw DDL, and its relationships.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SynonymItem {
    pub doc: SynonymDoc,
    pub ddl: String,
    pub relationships: Vec<Relationship>,
}

/// Complete extracted Oracle schema dataset ready for rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Schema {
    /// Extraction source name (e.g. database name or service identifier).
    pub source: String,
    /// Schema owner name (e.g. "MY_SCHEMA").
    pub owner: String,
    /// Extraction ISO timestamp (e.g. "2026-09-30T14:14:50Z").
    pub extraction_timestamp: Option<String>,
    pub tables: Vec<TableItem>,
    pub views: Vec<ViewItem>,
    pub functions: Vec<FunctionItem>,
    pub procedures: Vec<ProcedureItem>,
    pub packages: Vec<PackageItem>,
    pub indexes: Vec<IndexItem>,
    pub triggers: Vec<TriggerItem>,
    pub synonyms: Vec<SynonymItem>,
}

/// Adapts the domain `crate::model::SchemaModel` into `Schema` for unified rendering.
impl From<&crate::model::SchemaModel> for Schema {
    fn from(model: &crate::model::SchemaModel) -> Self {
        let source = model
            .metadata
            .get("source")
            .cloned()
            .unwrap_or_else(|| "ORACLE".to_string());
        let owner = model
            .metadata
            .get("owner")
            .cloned()
            .unwrap_or_default();
        let extraction_timestamp = model.metadata.get("timestamp").cloned();

        // 1. Tables
        let mut tables = Vec::new();
        for (table_key, table) in &model.tables {
            let col_docs = table
                .columns
                .iter()
                .map(|c| ColumnDoc {
                    name: c.name.clone(),
                    data_type: c.data_type.clone(),
                    nullable: c.nullable,
                    comment: c.comment.clone(),
                    position: Some(c.position),
                    default_value: c.data_default.clone(),
                })
                .collect();

            let cons_docs = table
                .constraints
                .iter()
                .map(|c| ConstraintDoc {
                    name: c.name.clone(),
                    constraint_type: c.constraint_type.label().to_string(),
                    columns: c.columns.clone(),
                    details: c.search_condition.clone().or_else(|| {
                        c.r_table_key.as_ref().map(|k| {
                            if c.r_columns.is_empty() {
                                k.to_string()
                            } else {
                                format!("{k} ({})", c.r_columns.join(", "))
                            }
                        })
                    }),
                    status: c.status.clone(),
                })
                .collect();

            let idx_docs = model
                .indexes
                .values()
                .filter(|idx| &idx.table_key == table_key)
                .map(|idx| IndexSummaryDoc {
                    name: idx.key.name.clone(),
                    index_type: idx.index_type.clone(),
                    columns: idx.column_names().into_iter().map(ToString::to_string).collect(),
                    status: idx.status.clone(),
                })
                .collect();

            let trg_docs = model
                .triggers
                .values()
                .filter(|trg| trg.base_object.as_ref() == Some(table_key))
                .map(|trg| TriggerSummaryDoc {
                    name: trg.key.name.clone(),
                    event: trg.triggering_event.clone(),
                    timing: trg.trigger_type.clone(),
                    status: trg.status.clone(),
                })
                .collect();

            // Find relationships where source == table_key
            let table_rels: Vec<Relationship> = model
                .relationships
                .iter()
                .filter(|r| &r.source == table_key)
                .map(|r| Relationship {
                    source_owner: r.source.owner.clone(),
                    source_name: r.source.name.clone(),
                    source_type: "Table".to_string(),
                    source_columns: r.source_columns.clone(),
                    target_owner: r.target.owner.clone(),
                    target_name: r.target.name.clone(),
                    target_type: "Table".to_string(),
                    target_columns: r.target_columns.clone(),
                    relationship_type: r.rel_type.label().to_string(),
                    constraint_name: r.constraint_name().map(ToString::to_string),
                    details: None,
                })
                .collect();

            let rel_links = table_rels
                .iter()
                .map(|r| RelationshipLinkDoc {
                    target_name: r.target_name.clone(),
                    target_file_name: format!("{}.md", r.target_name),
                    relationship_type: Some(r.relationship_type.clone()),
                })
                .collect();

            let doc = TableDoc {
                owner: table.key.owner.clone(),
                name: table.key.name.clone(),
                comment: table.comment.clone(),
                columns: col_docs,
                constraints: cons_docs,
                indexes: idx_docs,
                triggers: trg_docs,
                relationships: rel_links,
                ddl_file_name: None,
            };

            tables.push(TableItem {
                doc,
                ddl: table.ddl.clone().unwrap_or_default(),
                relationships: table_rels,
            });
        }

        // 2. Views
        let mut views = Vec::new();
        for (view_key, view) in &model.views {
            let col_docs = view
                .columns
                .iter()
                .map(|c| ColumnDoc {
                    name: c.name.clone(),
                    data_type: c.data_type.clone(),
                    nullable: c.nullable,
                    comment: c.comment.clone(),
                    position: Some(c.position),
                    default_value: c.data_default.clone(),
                })
                .collect();

            let view_rels: Vec<Relationship> = model
                .relationships
                .iter()
                .filter(|r| &r.source == view_key)
                .map(|r| Relationship {
                    source_owner: r.source.owner.clone(),
                    source_name: r.source.name.clone(),
                    source_type: "View".to_string(),
                    source_columns: r.source_columns.clone(),
                    target_owner: r.target.owner.clone(),
                    target_name: r.target.name.clone(),
                    target_type: "Object".to_string(),
                    target_columns: r.target_columns.clone(),
                    relationship_type: r.rel_type.label().to_string(),
                    constraint_name: r.constraint_name().map(ToString::to_string),
                    details: None,
                })
                .collect();

            let rel_links = view_rels
                .iter()
                .map(|r| RelationshipLinkDoc {
                    target_name: r.target_name.clone(),
                    target_file_name: format!("{}.md", r.target_name),
                    relationship_type: Some(r.relationship_type.clone()),
                })
                .collect();

            let doc = ViewDoc {
                owner: view.key.owner.clone(),
                name: view.key.name.clone(),
                comment: view.comment.clone(),
                columns: col_docs,
                dependencies: Vec::new(),
                relationships: rel_links,
                ddl_file_name: None,
            };

            views.push(ViewItem {
                doc,
                ddl: view.ddl.clone().unwrap_or_default(),
                relationships: view_rels,
            });
        }

        // 3. Routines (Functions & Procedures)
        let mut functions = Vec::new();
        let mut procedures = Vec::new();

        for (r_key, routine) in &model.routines {
            let params = routine
                .parameters
                .iter()
                .map(|p| ParameterDoc {
                    name: p.name.clone(),
                    data_type: p.data_type.clone(),
                    direction: p.in_out.to_string(),
                    default_value: p.default_value.clone(),
                    position: Some(p.position),
                })
                .collect();

            let routine_rels: Vec<Relationship> = model
                .relationships
                .iter()
                .filter(|r| &r.source == r_key)
                .map(|r| Relationship {
                    source_owner: r.source.owner.clone(),
                    source_name: r.source.name.clone(),
                    source_type: routine.routine_type.to_string(),
                    source_columns: Vec::new(),
                    target_owner: r.target.owner.clone(),
                    target_name: r.target.name.clone(),
                    target_type: "Object".to_string(),
                    target_columns: Vec::new(),
                    relationship_type: r.rel_type.label().to_string(),
                    constraint_name: None,
                    details: None,
                })
                .collect();

            let rel_links = routine_rels
                .iter()
                .map(|r| RelationshipLinkDoc {
                    target_name: r.target_name.clone(),
                    target_file_name: format!("{}.md", r.target_name),
                    relationship_type: Some(r.relationship_type.clone()),
                })
                .collect();

            if routine.is_function() {
                let doc = FunctionDoc {
                    owner: routine.key.owner.clone(),
                    name: routine.key.name.clone(),
                    comment: routine.comment.clone(),
                    parameters: params,
                    return_type: routine.return_type.clone(),
                    dependencies: Vec::new(),
                    relationships: rel_links,
                    ddl_file_name: None,
                };
                functions.push(FunctionItem {
                    doc,
                    ddl: routine.ddl.clone().unwrap_or_default(),
                    relationships: routine_rels,
                });
            } else {
                let doc = ProcedureDoc {
                    owner: routine.key.owner.clone(),
                    name: routine.key.name.clone(),
                    comment: routine.comment.clone(),
                    parameters: params,
                    dependencies: Vec::new(),
                    relationships: rel_links,
                    ddl_file_name: None,
                };
                procedures.push(ProcedureItem {
                    doc,
                    ddl: routine.ddl.clone().unwrap_or_default(),
                    relationships: routine_rels,
                });
            }
        }

        // 4. Packages
        let mut packages = Vec::new();
        for (pkg_key, pkg) in &model.packages {
            let pkg_rels: Vec<Relationship> = model
                .relationships
                .iter()
                .filter(|r| &r.source == pkg_key)
                .map(|r| Relationship {
                    source_owner: r.source.owner.clone(),
                    source_name: r.source.name.clone(),
                    source_type: "Package".to_string(),
                    source_columns: Vec::new(),
                    target_owner: r.target.owner.clone(),
                    target_name: r.target.name.clone(),
                    target_type: "Object".to_string(),
                    target_columns: Vec::new(),
                    relationship_type: r.rel_type.label().to_string(),
                    constraint_name: None,
                    details: None,
                })
                .collect();

            let rel_links = pkg_rels
                .iter()
                .map(|r| RelationshipLinkDoc {
                    target_name: r.target_name.clone(),
                    target_file_name: format!("{}.md", r.target_name),
                    relationship_type: Some(r.relationship_type.clone()),
                })
                .collect();

            let doc = PackageDoc {
                owner: pkg.key.owner.clone(),
                name: pkg.key.name.clone(),
                comment: pkg.comment.clone(),
                subprograms: Vec::new(),
                dependencies: Vec::new(),
                relationships: rel_links,
                spec_file_name: None,
                body_file_name: if pkg.has_body() {
                    Some("body.sql".to_string())
                } else {
                    None
                },
            };

            packages.push(PackageItem {
                doc,
                spec_ddl: pkg.spec_ddl.clone().unwrap_or_default(),
                body_ddl: pkg.body_ddl.clone(),
                relationships: pkg_rels,
            });
        }

        // 5. Indexes
        let mut indexes = Vec::new();
        for idx in model.indexes.values() {
            let cols = idx
                .columns
                .iter()
                .map(|c| IndexColumnDoc {
                    position: c.position,
                    name: c.name.clone(),
                    order: Some(c.descend.clone()),
                })
                .collect();

            let doc = IndexDoc {
                owner: idx.key.owner.clone(),
                name: idx.key.name.clone(),
                table_name: idx.table_key.name.clone(),
                index_type: idx.index_type.clone(),
                uniqueness: if idx.is_unique {
                    "UNIQUE".to_string()
                } else {
                    "NONUNIQUE".to_string()
                },
                status: idx.status.clone(),
                columns: cols,
                comment: None,
                relationships: Vec::new(),
                ddl_file_name: None,
            };

            indexes.push(IndexItem {
                doc,
                ddl: idx.ddl.clone().unwrap_or_default(),
                relationships: Vec::new(),
            });
        }

        // 6. Triggers
        let mut triggers = Vec::new();
        for trg in model.triggers.values() {
            let base_name = trg
                .base_object
                .as_ref()
                .map(|k| k.name.clone())
                .unwrap_or_default();

            let doc = TriggerDoc {
                owner: trg.key.owner.clone(),
                name: trg.key.name.clone(),
                base_object_name: base_name,
                base_object_type: "TABLE".to_string(),
                trigger_type: trg.trigger_type.clone(),
                triggering_event: trg.triggering_event.clone(),
                status: trg.status.clone(),
                dependencies: Vec::new(),
                comment: None,
                relationships: Vec::new(),
                ddl_file_name: None,
            };

            triggers.push(TriggerItem {
                doc,
                ddl: trg.ddl.clone().unwrap_or_default(),
                relationships: Vec::new(),
            });
        }

        // 7. Synonyms
        let mut synonyms = Vec::new();
        for syn in model.synonyms.values() {
            let doc = SynonymDoc {
                owner: syn.key.owner.clone(),
                name: syn.key.name.clone(),
                target_owner: Some(syn.target.owner.clone()),
                target_name: syn.target.name.clone(),
                target_type: None,
                is_public: syn.is_public,
                comment: None,
                relationships: Vec::new(),
                ddl_file_name: None,
            };

            synonyms.push(SynonymItem {
                doc,
                ddl: syn.ddl.clone().unwrap_or_default(),
                relationships: Vec::new(),
            });
        }

        Self {
            source,
            owner,
            extraction_timestamp,
            tables,
            views,
            functions,
            procedures,
            packages,
            indexes,
            triggers,
            synonyms,
        }
    }
}

/// Directly renders a domain [`crate::model::SchemaModel`] to an output filesystem directory.
pub fn render_schema_model_to_dir(
    model: &crate::model::SchemaModel,
    base_dir: &Path,
) -> Result<RenderSummary, RenderError> {
    let schema = Schema::from(model);
    render_schema_to_dir(&schema, base_dir)
}

/// Summary metrics returned upon successful schema rendering.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenderSummary {
    pub files_written: usize,
    pub tables_count: usize,
    pub views_count: usize,
    pub functions_count: usize,
    pub procedures_count: usize,
    pub packages_count: usize,
    pub indexes_count: usize,
    pub triggers_count: usize,
    pub synonyms_count: usize,
    pub relationships_count: usize,
}

// -----------------------------------------------------------------------------
// Orchestration & File Generation
// -----------------------------------------------------------------------------

/// Generates all relative file paths and rendered content strings for the complete schema in memory.
///
/// Validates naming and checks for collisions across all object families.
/// Guarantees that every generated file has Unix LF line endings (`\n`).
pub fn generate_schema_files(schema: &Schema) -> Result<Vec<(PathBuf, String)>, RenderError> {
    let mut files = Vec::new();
    let mut detector = CollisionDetector::new();

    // 1. Top-Level README.md
    let mut readme_index = SchemaIndex {
        source: schema.source.clone(),
        owner: schema.owner.clone(),
        extraction_timestamp: schema.extraction_timestamp.clone(),
        ..Default::default()
    };

    // 2. Tables
    for item in &schema.tables {
        let folder_name = sanitize_identifier(&item.doc.name)?;
        let obj_dir = PathBuf::from("tables").join(&folder_name);
        detector.register(&item.doc.name, &obj_dir)?;

        readme_index.tables.push(folder_name.clone());

        // table.sql
        let sql_path = obj_dir.join("table.sql");
        let sql_content = render_sql(&item.doc.owner, &item.doc.name, "TABLE", &item.ddl);
        files.push((sql_path, sql_content));

        // table.md
        let md_path = obj_dir.join("table.md");
        let md_content = render_table_md(&item.doc);
        files.push((md_path, md_content));

        // relationships/<TARGET>.md
        render_object_relationships(&item.doc.name, &obj_dir, &item.relationships, &mut files)?;
    }

    // 3. Views
    for item in &schema.views {
        let folder_name = sanitize_identifier(&item.doc.name)?;
        let obj_dir = PathBuf::from("views").join(&folder_name);
        detector.register(&item.doc.name, &obj_dir)?;

        readme_index.views.push(folder_name.clone());

        let sql_path = obj_dir.join("view.sql");
        let sql_content = render_sql(&item.doc.owner, &item.doc.name, "VIEW", &item.ddl);
        files.push((sql_path, sql_content));

        let md_path = obj_dir.join("view.md");
        let md_content = render_view_md(&item.doc);
        files.push((md_path, md_content));

        render_object_relationships(&item.doc.name, &obj_dir, &item.relationships, &mut files)?;
    }

    // 4. Functions
    for item in &schema.functions {
        let folder_name = sanitize_identifier(&item.doc.name)?;
        let obj_dir = PathBuf::from("functions").join(&folder_name);
        detector.register(&item.doc.name, &obj_dir)?;

        readme_index.functions.push(folder_name.clone());

        let sql_path = obj_dir.join("function.sql");
        let sql_content = render_sql(&item.doc.owner, &item.doc.name, "FUNCTION", &item.ddl);
        files.push((sql_path, sql_content));

        let md_path = obj_dir.join("function.md");
        let md_content = render_function_md(&item.doc);
        files.push((md_path, md_content));

        render_object_relationships(&item.doc.name, &obj_dir, &item.relationships, &mut files)?;
    }

    // 5. Procedures
    for item in &schema.procedures {
        let folder_name = sanitize_identifier(&item.doc.name)?;
        let obj_dir = PathBuf::from("procedures").join(&folder_name);
        detector.register(&item.doc.name, &obj_dir)?;

        readme_index.procedures.push(folder_name.clone());

        let sql_path = obj_dir.join("procedure.sql");
        let sql_content = render_sql(&item.doc.owner, &item.doc.name, "PROCEDURE", &item.ddl);
        files.push((sql_path, sql_content));

        let md_path = obj_dir.join("procedure.md");
        let md_content = render_procedure_md(&item.doc);
        files.push((md_path, md_content));

        render_object_relationships(&item.doc.name, &obj_dir, &item.relationships, &mut files)?;
    }

    // 6. Packages
    for item in &schema.packages {
        let folder_name = sanitize_identifier(&item.doc.name)?;
        let obj_dir = PathBuf::from("packages").join(&folder_name);
        detector.register(&item.doc.name, &obj_dir)?;

        readme_index.packages.push(folder_name.clone());

        // spec.sql
        let spec_path = obj_dir.join("spec.sql");
        let spec_content = render_sql(&item.doc.owner, &item.doc.name, "PACKAGE SPEC", &item.spec_ddl);
        files.push((spec_path, spec_content));

        // body.sql (if body present)
        if let Some(body_ddl) = &item.body_ddl {
            let body_path = obj_dir.join("body.sql");
            let body_content = render_sql(&item.doc.owner, &item.doc.name, "PACKAGE BODY", body_ddl);
            files.push((body_path, body_content));
        }

        let md_path = obj_dir.join("package.md");
        let md_content = render_package_md(&item.doc);
        files.push((md_path, md_content));

        render_object_relationships(&item.doc.name, &obj_dir, &item.relationships, &mut files)?;
    }

    // 7. Indexes
    for item in &schema.indexes {
        let folder_name = sanitize_identifier(&item.doc.name)?;
        let obj_dir = PathBuf::from("indexes").join(&folder_name);
        detector.register(&item.doc.name, &obj_dir)?;

        readme_index.indexes.push(folder_name.clone());

        let sql_path = obj_dir.join("index.sql");
        let sql_content = render_sql(&item.doc.owner, &item.doc.name, "INDEX", &item.ddl);
        files.push((sql_path, sql_content));

        let md_path = obj_dir.join("index.md");
        let md_content = render_index_md(&item.doc);
        files.push((md_path, md_content));

        render_object_relationships(&item.doc.name, &obj_dir, &item.relationships, &mut files)?;
    }

    // 8. Triggers
    for item in &schema.triggers {
        let folder_name = sanitize_identifier(&item.doc.name)?;
        let obj_dir = PathBuf::from("triggers").join(&folder_name);
        detector.register(&item.doc.name, &obj_dir)?;

        readme_index.triggers.push(folder_name.clone());

        let sql_path = obj_dir.join("trigger.sql");
        let sql_content = render_sql(&item.doc.owner, &item.doc.name, "TRIGGER", &item.ddl);
        files.push((sql_path, sql_content));

        let md_path = obj_dir.join("trigger.md");
        let md_content = render_trigger_md(&item.doc);
        files.push((md_path, md_content));

        render_object_relationships(&item.doc.name, &obj_dir, &item.relationships, &mut files)?;
    }

    // 9. Synonyms
    for item in &schema.synonyms {
        let folder_name = sanitize_identifier(&item.doc.name)?;
        let obj_dir = PathBuf::from("synonyms").join(&folder_name);
        detector.register(&item.doc.name, &obj_dir)?;

        readme_index.synonyms.push(folder_name.clone());

        let sql_path = obj_dir.join("synonym.sql");
        let sql_content = render_sql(&item.doc.owner, &item.doc.name, "SYNONYM", &item.ddl);
        files.push((sql_path, sql_content));

        let md_path = obj_dir.join("synonym.md");
        let md_content = render_synonym_md(&item.doc);
        files.push((md_path, md_content));

        render_object_relationships(&item.doc.name, &obj_dir, &item.relationships, &mut files)?;
    }

    // Top-Level README
    let readme_content = render_schema_readme(&readme_index);
    files.push((PathBuf::from("README.md"), readme_content));

    Ok(files)
}

/// Helper to render atomic target relationships for a given object directory.
fn render_object_relationships(
    source_name: &str,
    obj_dir: &Path,
    relationships: &[Relationship],
    files: &mut Vec<(PathBuf, String)>,
) -> Result<(), RenderError> {
    if relationships.is_empty() {
        return Ok(());
    }

    // Group relationships by target name
    let mut by_target: HashMap<String, Vec<Relationship>> = HashMap::new();
    for rel in relationships {
        by_target
            .entry(rel.target_name.clone())
            .or_default()
            .push(rel.clone());
    }

    let rel_dir = obj_dir.join("relationships");
    let mut sorted_targets: Vec<String> = by_target.keys().cloned().collect();
    sorted_targets.sort();

    for target in sorted_targets {
        let rel_list = &by_target[&target];
        let target_file_name = format!("{}.md", sanitize_identifier(&target)?);
        let rel_file_path = rel_dir.join(target_file_name);
        let content = render_target_relationships(source_name, &target, rel_list);
        files.push((rel_file_path, content));
    }

    Ok(())
}

/// Writes all generated schema files directly to the target output directory.
///
/// Enforces:
/// 1. Directories created as needed.
/// 2. Files written with strictly Unix LF line endings (`\n`) as raw UTF-8 bytes.
/// 3. Returns a [`RenderSummary`] with detailed generation metrics.
pub fn render_schema_to_dir(schema: &Schema, base_dir: &Path) -> Result<RenderSummary, RenderError> {
    let files = generate_schema_files(schema)?;

    let mut relationships_count = 0;
    for item in &schema.tables {
        relationships_count += item.relationships.len();
    }
    for item in &schema.views {
        relationships_count += item.relationships.len();
    }
    for item in &schema.packages {
        relationships_count += item.relationships.len();
    }

    for (rel_path, content) in &files {
        let full_path = base_dir.join(rel_path);
        if let Some(parent) = full_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Write raw bytes directly to ensure no OS-specific CRLF translation occurs
        std::fs::write(&full_path, content.as_bytes())?;
    }

    Ok(RenderSummary {
        files_written: files.len(),
        tables_count: schema.tables.len(),
        views_count: schema.views.len(),
        functions_count: schema.functions.len(),
        procedures_count: schema.procedures.len(),
        packages_count: schema.packages.len(),
        indexes_count: schema.indexes.len(),
        triggers_count: schema.triggers.len(),
        synonyms_count: schema.synonyms.len(),
        relationships_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        Column, Constraint, ObjectKey, Package,
        Relationship as ModelRelationship, Routine, SchemaModel, Table,
    };

    #[test]
    fn test_sanitization_rules() {
        assert_eq!(sanitize_identifier("INVENTORY_LEDGER").unwrap(), "INVENTORY_LEDGER");
        assert_eq!(sanitize_identifier(r#""INVENTORY_LEDGER""#).unwrap(), "INVENTORY_LEDGER");
        assert_eq!(sanitize_identifier(r#""MY/OBJECT""#).unwrap(), "MY_OBJECT");
        assert_eq!(sanitize_identifier("AUX").unwrap(), "_AUX");
        assert_eq!(sanitize_identifier("CON").unwrap(), "_CON");
        assert!(sanitize_identifier("..").is_err());
        assert!(sanitize_identifier("").is_err());
    }

    #[test]
    fn test_collision_detector() {
        let mut detector = CollisionDetector::new();
        let path1 = PathBuf::from("tables/INVENTORY_LEDGER");
        let path2 = PathBuf::from("tables/inventory_ledger");

        assert!(detector.register("INVENTORY_LEDGER", &path1).is_ok());
        // Same identifier again is OK
        assert!(detector.register("INVENTORY_LEDGER", &path1).is_ok());

        // Collision with distinct identifier on case-insensitive path
        let err = detector.register("OTHER_LEDGER", &path2).unwrap_err();
        match err {
            RenderError::Collision {
                first_identifier,
                second_identifier,
                ..
            } => {
                assert_eq!(first_identifier, "INVENTORY_LEDGER");
                assert_eq!(second_identifier, "OTHER_LEDGER");
            }
            _ => panic!("Expected Collision error"),
        }
    }

    #[test]
    fn test_schema_model_adaptation_and_end_to_end_rendering() {
        let mut model = SchemaModel::new();
        model
            .metadata
            .insert("source".to_string(), "DEMO_DB".to_string());
        model
            .metadata
            .insert("owner".to_string(), "MY_SCHEMA".to_string());
        model
            .metadata
            .insert("timestamp".to_string(), "2026-09-30T14:14:50Z".to_string());

        // Table INVENTORY_LEDGER
        let ledger_key = ObjectKey::new("MY_SCHEMA", "INVENTORY_LEDGER");
        let mut ledger = Table::new(ledger_key.clone());
        ledger.comment = Some("Movement records".to_string());
        ledger.ddl = Some("CREATE TABLE MY_SCHEMA.INVENTORY_LEDGER (ID NUMBER(10));".to_string());
        ledger.add_column(Column::new("ID", "NUMBER(10)", false, 1));
        ledger.add_column(Column::new("PRODUCT_CODE", "VARCHAR2(50)", true, 2));
        ledger.add_constraint(Constraint::primary_key("PK_INVENTORY_LEDGER", vec!["ID".to_string()]));
        model.tables.insert(ledger_key.clone(), ledger);

        // Table PRODUCTS
        let products_key = ObjectKey::new("MY_SCHEMA", "PRODUCTS");
        let mut products = Table::new(products_key.clone());
        products.comment = None; // Empty description test!
        products.ddl = Some("CREATE TABLE MY_SCHEMA.PRODUCTS (PRODUCT_CODE VARCHAR2(50));".to_string());
        products.add_column(Column::new("PRODUCT_CODE", "VARCHAR2(50)", false, 1));
        model.tables.insert(products_key.clone(), products);

        // Relationship INVENTORY_LEDGER -> PRODUCTS
        let rel = ModelRelationship::foreign_key(
            ledger_key.clone(),
            products_key.clone(),
            vec!["PRODUCT_CODE".to_string()],
            vec!["PRODUCT_CODE".to_string()],
            Some("FK_LEDGER_PRODUCT".to_string()),
        );
        model.relationships.insert(rel);

        // Package PKG_INVENTORY
        let pkg_key = ObjectKey::new("MY_SCHEMA", "PKG_INVENTORY");
        let pkg = Package::new(pkg_key.clone())
            .with_spec_ddl("CREATE OR REPLACE PACKAGE PKG_INVENTORY AS END;")
            .with_body_ddl("CREATE OR REPLACE PACKAGE BODY PKG_INVENTORY AS END;");
        model.packages.insert(pkg_key, pkg);

        // Routine FN_CALC
        let fn_key = ObjectKey::new("MY_SCHEMA", "FN_CALC");
        let mut func = Routine::function(fn_key.clone(), Some("NUMBER".to_string()));
        func.ddl = Some("CREATE OR REPLACE FUNCTION FN_CALC RETURN NUMBER AS BEGIN RETURN 1; END;".to_string());
        model.routines.insert(fn_key, func);

        // Convert to Schema
        let schema = Schema::from(&model);
        assert_eq!(schema.tables.len(), 2);
        assert_eq!(schema.packages.len(), 1);
        assert_eq!(schema.functions.len(), 1);

        // Generate files in-memory
        let files = generate_schema_files(&schema).unwrap();

        // Check required files:
        // README.md
        // tables/INVENTORY_LEDGER/table.sql
        // tables/INVENTORY_LEDGER/table.md
        // tables/INVENTORY_LEDGER/relationships/PRODUCTS.md
        // tables/PRODUCTS/table.sql
        // tables/PRODUCTS/table.md
        // packages/PKG_INVENTORY/spec.sql
        // packages/PKG_INVENTORY/body.sql
        // packages/PKG_INVENTORY/package.md
        // functions/FN_CALC/function.sql
        // functions/FN_CALC/function.md
        assert_eq!(files.len(), 11);

        // Verify LF line endings on every generated file
        for (path, content) in &files {
            assert!(
                !content.contains("\r"),
                "File at {path:?} contained CRLF line ending"
            );
            assert!(
                content.ends_with('\n'),
                "File at {path:?} did not end with LF"
            );
        }

        // Verify INVENTORY_LEDGER table.md has all 7 sections
        let ledger_md = files
            .iter()
            .find(|(p, _)| p == &PathBuf::from("tables/INVENTORY_LEDGER/table.md"))
            .unwrap()
            .1
            .as_str();

        assert!(ledger_md.contains("## Description"));
        assert!(ledger_md.contains("## Columns"));
        assert!(ledger_md.contains("## Constraints"));
        assert!(ledger_md.contains("## Indexes"));
        assert!(ledger_md.contains("## Triggers"));
        assert!(ledger_md.contains("## Relationships"));
        assert!(ledger_md.contains("## DDL"));
        assert!(ledger_md.contains("[table.sql](./table.sql)"));
        assert!(ledger_md.contains("- [PRODUCTS](./relationships/PRODUCTS.md) (Foreign key)"));

        // Verify PRODUCTS table.md has empty description (no business inference)
        let products_md = files
            .iter()
            .find(|(p, _)| p == &PathBuf::from("tables/PRODUCTS/table.md"))
            .unwrap()
            .1
            .as_str();

        assert!(products_md.contains("## Description\n\n## Columns"));

        // Verify relationship document format (FRD §9)
        let rel_md = files
            .iter()
            .find(|(p, _)| p == &PathBuf::from("tables/INVENTORY_LEDGER/relationships/PRODUCTS.md"))
            .unwrap()
            .1
            .as_str();

        assert!(rel_md.contains("# Relationship: INVENTORY_LEDGER → PRODUCTS"));
        assert!(rel_md.contains("## Type\n\nForeign key"));
        assert!(rel_md.contains("- Column: PRODUCT_CODE"));
        assert!(rel_md.contains("## Constraint\n\nFK_LEDGER_PRODUCT"));

        // Verify Package spec and body SQL files and package.md
        let spec_sql = files
            .iter()
            .find(|(p, _)| p == &PathBuf::from("packages/PKG_INVENTORY/spec.sql"))
            .unwrap()
            .1
            .as_str();
        assert!(spec_sql.contains("-- Object type: PACKAGE SPEC"));

        let body_sql = files
            .iter()
            .find(|(p, _)| p == &PathBuf::from("packages/PKG_INVENTORY/body.sql"))
            .unwrap()
            .1
            .as_str();
        assert!(body_sql.contains("-- Object type: PACKAGE BODY"));

        let pkg_md = files
            .iter()
            .find(|(p, _)| p == &PathBuf::from("packages/PKG_INVENTORY/package.md"))
            .unwrap()
            .1
            .as_str();
        assert!(pkg_md.contains("- [spec.sql](./spec.sql)"));
        assert!(pkg_md.contains("- [body.sql](./body.sql)"));

        // Verify README.md counts and links
        let readme_md = files
            .iter()
            .find(|(p, _)| p == &PathBuf::from("README.md"))
            .unwrap()
            .1
            .as_str();
        assert!(readme_md.contains("| Tables | 2 |"));
        assert!(readme_md.contains("| Packages | 1 |"));
        assert!(readme_md.contains("| Functions | 1 |"));
        assert!(readme_md.contains("| **Total** | **4** |"));
        assert!(readme_md.contains("- [INVENTORY_LEDGER](tables/INVENTORY_LEDGER/table.md)"));
        assert!(readme_md.contains("- [PRODUCTS](tables/PRODUCTS/table.md)"));
    }
}
