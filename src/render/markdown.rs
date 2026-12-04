//! Deterministic structural Markdown rendering.
//!
//! Renders factual, machine-readable Markdown documents for all extractable object families:
//! - Tables (`table.md`) with strictly ordered stable sections:
//!   `## Description`, `## Columns`, `## Constraints`, `## Indexes`, `## Triggers`, `## Relationships`, `## DDL`
//! - Views (`view.md`)
//! - Functions (`function.md`)
//! - Procedures (`procedure.md`)
//! - Packages (`package.md` with `spec.sql` and `body.sql` links)
//! - Indexes (`index.md`)
//! - Triggers (`trigger.md`)
//! - Synonyms (`synonym.md`)
//!
//! Required evidence:
//! - SRS.md §8 (Object Families)
//! - SRS.md §13 (Output Layout)
//! - SRS.md §14 (Generated Markdown)
//! - SRS.md §21 (Determinism Requirements)
//! - FRD.md §3 (Supported Object Behaviour)
//! - FRD.md §8.2 (Structural Markdown)
//! - FRD.md §20 (Agent-Oriented Requirements)
//! - FRD.md §21 (Non-goal: No inferred business semantics; empty descriptions when comments are null)

use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

use super::sql::normalize_line_endings;

/// Escapes a string for safe inclusion in a Markdown table cell.
///
/// Replaces pipes `|` with `\|` and newline sequences with `<br>`.
pub fn escape_markdown_table_cell(cell: &str) -> String {
    let normalized = normalize_line_endings(cell);
    let trimmed = normalized.trim();
    let mut out = String::with_capacity(trimmed.len() + 8);
    for c in trimmed.chars() {
        match c {
            '|' => out.push_str(r"\|"),
            '\n' => out.push_str("<br>"),
            other => out.push(other),
        }
    }
    out
}

// -----------------------------------------------------------------------------
// Shared Supporting Models
// -----------------------------------------------------------------------------

/// Represents column metadata for tables and views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnDoc {
    /// Column name (e.g. "PRODUCT_CODE").
    pub name: String,
    /// Formatted Oracle data type (e.g. "NUMBER(10)", "VARCHAR2(100)").
    pub data_type: String,
    /// Nullability flag (`true` if nullable, `false` if NOT NULL).
    pub nullable: bool,
    /// Raw Oracle column comment, if any.
    pub comment: Option<String>,
    /// Column position/ordinal in table.
    pub position: Option<u32>,
    /// Default expression or value, if any.
    pub default_value: Option<String>,
}

/// Represents constraint metadata for a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConstraintDoc {
    /// Constraint identifier (e.g. "PK_INVENTORY_LEDGER").
    pub name: String,
    /// Constraint type (e.g. "Primary Key", "Foreign Key", "Unique", "Check").
    pub constraint_type: String,
    /// Participating columns in order.
    pub columns: Vec<String>,
    /// Search condition for check constraints or target table/columns for foreign keys.
    pub details: Option<String>,
    /// Constraint status (e.g. "ENABLED", "DISABLED").
    pub status: Option<String>,
}

/// Summary of an index associated with a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexSummaryDoc {
    /// Index identifier (e.g. "IDX_LEDGER_DATE").
    pub name: String,
    /// Index type (e.g. "NORMAL", "BITMAP", "UNIQUE").
    pub index_type: String,
    /// Indexed columns in order.
    pub columns: Vec<String>,
    /// Index status (e.g. "VALID", "UNUSABLE").
    pub status: Option<String>,
}

/// Summary of a trigger attached to a base object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerSummaryDoc {
    /// Trigger identifier (e.g. "TRG_LEDGER_AUDIT").
    pub name: String,
    /// Triggering event (e.g. "INSERT OR UPDATE").
    pub event: String,
    /// Trigger timing (e.g. "BEFORE EACH ROW", "AFTER STATEMENT").
    pub timing: String,
    /// Trigger status (e.g. "ENABLED", "DISABLED").
    pub status: Option<String>,
}

/// Represents an external dependency link (e.g. view source or PL/SQL dependency).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyDoc {
    /// Target referenced object identifier (e.g. "INVENTORY_LEDGER").
    pub name: String,
    /// Target object type (e.g. "TABLE", "VIEW", "PACKAGE").
    pub object_type: String,
    /// Owner of the target object if distinct or specified.
    pub owner: Option<String>,
}

/// Parameter definition for functions and procedures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParameterDoc {
    /// Parameter identifier (e.g. "P_PRODUCT_CODE").
    pub name: String,
    /// Data type of the parameter (e.g. "NUMBER").
    pub data_type: String,
    /// Direction (e.g. "IN", "OUT", "IN OUT").
    pub direction: String,
    /// Default expression if defined.
    pub default_value: Option<String>,
    /// Position ordinal.
    pub position: Option<u32>,
}

/// Subprogram (procedure or function) declared in a package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageSubprogramDoc {
    /// Subprogram name (e.g. "CALC_STOCK").
    pub name: String,
    /// Subprogram type (e.g. "PROCEDURE", "FUNCTION").
    pub subprogram_type: String,
    /// Description / comment if available.
    pub description: Option<String>,
}

/// Detailed column specification for standalone index documents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexColumnDoc {
    /// Column position in the index.
    pub position: u32,
    /// Column name or expression.
    pub name: String,
    /// Sort order (e.g. "ASC", "DESC").
    pub order: Option<String>,
}

/// Link to an atomic relationship markdown file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelationshipLinkDoc {
    /// Target object identifier displayed in link text (e.g. "PRODUCTS").
    pub target_name: String,
    /// Target markdown file name inside `relationships/` (e.g. "PRODUCTS.md").
    pub target_file_name: String,
    /// Optional relationship qualification (e.g. "Foreign key").
    pub relationship_type: Option<String>,
}

// -----------------------------------------------------------------------------
// Document Types
// -----------------------------------------------------------------------------

/// Data required to render `tables/<TABLE>/table.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableDoc {
    pub owner: String,
    pub name: String,
    pub comment: Option<String>,
    pub columns: Vec<ColumnDoc>,
    pub constraints: Vec<ConstraintDoc>,
    pub indexes: Vec<IndexSummaryDoc>,
    pub triggers: Vec<TriggerSummaryDoc>,
    pub relationships: Vec<RelationshipLinkDoc>,
    /// Relative DDL file name (defaults to "table.sql").
    pub ddl_file_name: Option<String>,
}

/// Data required to render `views/<VIEW>/view.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewDoc {
    pub owner: String,
    pub name: String,
    pub comment: Option<String>,
    pub columns: Vec<ColumnDoc>,
    pub dependencies: Vec<DependencyDoc>,
    pub relationships: Vec<RelationshipLinkDoc>,
    pub ddl_file_name: Option<String>,
}

/// Data required to render `functions/<FUNCTION>/function.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionDoc {
    pub owner: String,
    pub name: String,
    pub comment: Option<String>,
    pub parameters: Vec<ParameterDoc>,
    pub return_type: Option<String>,
    pub dependencies: Vec<DependencyDoc>,
    pub relationships: Vec<RelationshipLinkDoc>,
    pub ddl_file_name: Option<String>,
}

/// Data required to render `procedures/<PROCEDURE>/procedure.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcedureDoc {
    pub owner: String,
    pub name: String,
    pub comment: Option<String>,
    pub parameters: Vec<ParameterDoc>,
    pub dependencies: Vec<DependencyDoc>,
    pub relationships: Vec<RelationshipLinkDoc>,
    pub ddl_file_name: Option<String>,
}

/// Data required to render `packages/<PACKAGE>/package.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageDoc {
    pub owner: String,
    pub name: String,
    pub comment: Option<String>,
    pub subprograms: Vec<PackageSubprogramDoc>,
    pub dependencies: Vec<DependencyDoc>,
    pub relationships: Vec<RelationshipLinkDoc>,
    /// Package spec DDL filename (defaults to "spec.sql").
    pub spec_file_name: Option<String>,
    /// Package body DDL filename (defaults to "body.sql").
    pub body_file_name: Option<String>,
}

/// Data required to render `indexes/<INDEX>/index.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexDoc {
    pub owner: String,
    pub name: String,
    pub table_name: String,
    pub index_type: String,
    pub uniqueness: String,
    pub status: Option<String>,
    pub columns: Vec<IndexColumnDoc>,
    pub comment: Option<String>,
    pub relationships: Vec<RelationshipLinkDoc>,
    pub ddl_file_name: Option<String>,
}

/// Data required to render `triggers/<TRIGGER>/trigger.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerDoc {
    pub owner: String,
    pub name: String,
    pub base_object_name: String,
    pub base_object_type: String,
    pub trigger_type: String,
    pub triggering_event: String,
    pub status: Option<String>,
    pub dependencies: Vec<DependencyDoc>,
    pub comment: Option<String>,
    pub relationships: Vec<RelationshipLinkDoc>,
    pub ddl_file_name: Option<String>,
}

/// Data required to render `synonyms/<SYNONYM>/synonym.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SynonymDoc {
    pub owner: String,
    pub name: String,
    pub target_owner: Option<String>,
    pub target_name: String,
    pub target_type: Option<String>,
    pub is_public: bool,
    pub comment: Option<String>,
    pub relationships: Vec<RelationshipLinkDoc>,
    pub ddl_file_name: Option<String>,
}

// -----------------------------------------------------------------------------
// Rendering Implementations
// -----------------------------------------------------------------------------

/// Renders a table's structural documentation (`table.md`).
///
/// Follows FRD.md §8.2:
/// Sections rendered in strict order:
/// 1. `# <TABLE_NAME>`
/// 2. `## Description` (empty if Oracle comment is null; no inferred business semantics)
/// 3. `## Columns`
/// 4. `## Constraints`
/// 5. `## Indexes`
/// 6. `## Triggers`
/// 7. `## Relationships`
/// 8. `## DDL`
pub fn render_table_md(doc: &TableDoc) -> String {
    let mut out = String::new();

    // 1. Title
    let _ = writeln!(out, "# {}", doc.name.trim());
    out.push('\n');

    // 2. ## Description
    render_description_section(&mut out, doc.comment.as_deref());

    // 3. ## Columns
    out.push_str("## Columns\n\n");
    if doc.columns.is_empty() {
        out.push_str("*None*\n\n");
    } else {
        out.push_str("| Name | Type | Nullable | Comment |\n");
        out.push_str("|---|---|---|---|\n");
        let mut sorted_columns = doc.columns.clone();
        sorted_columns.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.name.cmp(&b.name)));
        for col in sorted_columns {
            let nullable_str = if col.nullable { "Y" } else { "N" };
            let comment_str = col.comment.as_deref().unwrap_or("");
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} |",
                escape_markdown_table_cell(&col.name),
                escape_markdown_table_cell(&col.data_type),
                nullable_str,
                escape_markdown_table_cell(comment_str),
            );
        }
        out.push('\n');
    }

    // 4. ## Constraints
    out.push_str("## Constraints\n\n");
    if doc.constraints.is_empty() {
        out.push_str("*None*\n\n");
    } else {
        out.push_str("| Name | Type | Columns | Details | Status |\n");
        out.push_str("|---|---|---|---|---|\n");
        let mut sorted_constraints = doc.constraints.clone();
        sorted_constraints.sort_by(|a, b| a.name.cmp(&b.name));
        for c in sorted_constraints {
            let cols_str = c.columns.join(", ");
            let details_str = c.details.as_deref().unwrap_or("");
            let status_str = c.status.as_deref().unwrap_or("");
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                escape_markdown_table_cell(&c.name),
                escape_markdown_table_cell(&c.constraint_type),
                escape_markdown_table_cell(&cols_str),
                escape_markdown_table_cell(details_str),
                escape_markdown_table_cell(status_str),
            );
        }
        out.push('\n');
    }

    // 5. ## Indexes
    out.push_str("## Indexes\n\n");
    if doc.indexes.is_empty() {
        out.push_str("*None*\n\n");
    } else {
        out.push_str("| Name | Type | Columns | Status |\n");
        out.push_str("|---|---|---|---|\n");
        let mut sorted_indexes = doc.indexes.clone();
        sorted_indexes.sort_by(|a, b| a.name.cmp(&b.name));
        for idx in sorted_indexes {
            let cols_str = idx.columns.join(", ");
            let status_str = idx.status.as_deref().unwrap_or("");
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} |",
                escape_markdown_table_cell(&idx.name),
                escape_markdown_table_cell(&idx.index_type),
                escape_markdown_table_cell(&cols_str),
                escape_markdown_table_cell(status_str),
            );
        }
        out.push('\n');
    }

    // 6. ## Triggers
    out.push_str("## Triggers\n\n");
    if doc.triggers.is_empty() {
        out.push_str("*None*\n\n");
    } else {
        out.push_str("| Name | Event | Timing | Status |\n");
        out.push_str("|---|---|---|---|\n");
        let mut sorted_triggers = doc.triggers.clone();
        sorted_triggers.sort_by(|a, b| a.name.cmp(&b.name));
        for trg in sorted_triggers {
            let status_str = trg.status.as_deref().unwrap_or("");
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} |",
                escape_markdown_table_cell(&trg.name),
                escape_markdown_table_cell(&trg.event),
                escape_markdown_table_cell(&trg.timing),
                escape_markdown_table_cell(status_str),
            );
        }
        out.push('\n');
    }

    // 7. ## Relationships
    out.push_str("## Relationships\n\n");
    render_relationship_links_section(&mut out, &doc.relationships);

    // 8. ## DDL
    let ddl_file = doc.ddl_file_name.as_deref().unwrap_or("table.sql");
    out.push_str("## DDL\n\n");
    let _ = writeln!(out, "[{ddl_file}](./{ddl_file})");

    normalize_line_endings(&out)
}

/// Renders a view's structural documentation (`view.md`).
pub fn render_view_md(doc: &ViewDoc) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "# {}", doc.name.trim());
    out.push('\n');

    render_description_section(&mut out, doc.comment.as_deref());

    out.push_str("## Columns\n\n");
    if doc.columns.is_empty() {
        out.push_str("*None*\n\n");
    } else {
        out.push_str("| Name | Type | Nullable | Comment |\n");
        out.push_str("|---|---|---|---|\n");
        let mut sorted_columns = doc.columns.clone();
        sorted_columns.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.name.cmp(&b.name)));
        for col in sorted_columns {
            let nullable_str = if col.nullable { "Y" } else { "N" };
            let comment_str = col.comment.as_deref().unwrap_or("");
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} |",
                escape_markdown_table_cell(&col.name),
                escape_markdown_table_cell(&col.data_type),
                nullable_str,
                escape_markdown_table_cell(comment_str),
            );
        }
        out.push('\n');
    }

    out.push_str("## Dependencies\n\n");
    render_dependencies_table(&mut out, &doc.dependencies);

    out.push_str("## Relationships\n\n");
    render_relationship_links_section(&mut out, &doc.relationships);

    let ddl_file = doc.ddl_file_name.as_deref().unwrap_or("view.sql");
    out.push_str("## DDL\n\n");
    let _ = writeln!(out, "[{ddl_file}](./{ddl_file})");

    normalize_line_endings(&out)
}

/// Renders a function's structural documentation (`function.md`).
pub fn render_function_md(doc: &FunctionDoc) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "# {}", doc.name.trim());
    out.push('\n');

    render_description_section(&mut out, doc.comment.as_deref());

    if let Some(ret) = &doc.return_type {
        let trimmed = ret.trim();
        if !trimmed.is_empty() {
            out.push_str("## Return Type\n\n");
            let _ = writeln!(out, "{trimmed}\n");
        }
    }

    out.push_str("## Parameters\n\n");
    render_parameters_table(&mut out, &doc.parameters);

    out.push_str("## Dependencies\n\n");
    render_dependencies_table(&mut out, &doc.dependencies);

    out.push_str("## Relationships\n\n");
    render_relationship_links_section(&mut out, &doc.relationships);

    let ddl_file = doc.ddl_file_name.as_deref().unwrap_or("function.sql");
    out.push_str("## DDL\n\n");
    let _ = writeln!(out, "[{ddl_file}](./{ddl_file})");

    normalize_line_endings(&out)
}

/// Renders a procedure's structural documentation (`procedure.md`).
pub fn render_procedure_md(doc: &ProcedureDoc) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "# {}", doc.name.trim());
    out.push('\n');

    render_description_section(&mut out, doc.comment.as_deref());

    out.push_str("## Parameters\n\n");
    render_parameters_table(&mut out, &doc.parameters);

    out.push_str("## Dependencies\n\n");
    render_dependencies_table(&mut out, &doc.dependencies);

    out.push_str("## Relationships\n\n");
    render_relationship_links_section(&mut out, &doc.relationships);

    let ddl_file = doc.ddl_file_name.as_deref().unwrap_or("procedure.sql");
    out.push_str("## DDL\n\n");
    let _ = writeln!(out, "[{ddl_file}](./{ddl_file})");

    normalize_line_endings(&out)
}

/// Renders a package's structural documentation (`package.md`).
///
/// Follows FRD.md §3.5: exposes `spec.sql` and `body.sql` links separately.
pub fn render_package_md(doc: &PackageDoc) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "# {}", doc.name.trim());
    out.push('\n');

    render_description_section(&mut out, doc.comment.as_deref());

    out.push_str("## Subprograms\n\n");
    if doc.subprograms.is_empty() {
        out.push_str("*None*\n\n");
    } else {
        out.push_str("| Name | Type | Description |\n");
        out.push_str("|---|---|---|\n");
        let mut sorted = doc.subprograms.clone();
        sorted.sort_by(|a, b| a.name.cmp(&b.name));
        for sp in sorted {
            let desc_str = sp.description.as_deref().unwrap_or("");
            let _ = writeln!(
                out,
                "| {} | {} | {} |",
                escape_markdown_table_cell(&sp.name),
                escape_markdown_table_cell(&sp.subprogram_type),
                escape_markdown_table_cell(desc_str),
            );
        }
        out.push('\n');
    }

    out.push_str("## Dependencies\n\n");
    render_dependencies_table(&mut out, &doc.dependencies);

    out.push_str("## Relationships\n\n");
    render_relationship_links_section(&mut out, &doc.relationships);

    out.push_str("## DDL\n\n");
    let spec_file = doc.spec_file_name.as_deref().unwrap_or("spec.sql");
    let _ = writeln!(out, "- [{spec_file}](./{spec_file})");
    if let Some(body_file) = doc.body_file_name.as_deref() {
        let _ = writeln!(out, "- [{body_file}](./{body_file})");
    } else {
        out.push_str("- [body.sql](./body.sql)\n");
    }

    normalize_line_endings(&out)
}

/// Renders an index's structural documentation (`index.md`).
pub fn render_index_md(doc: &IndexDoc) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "# {}", doc.name.trim());
    out.push('\n');

    render_description_section(&mut out, doc.comment.as_deref());

    out.push_str("## Details\n\n");
    let _ = writeln!(out, "- **Table:** {}", doc.table_name.trim());
    let _ = writeln!(out, "- **Type:** {}", doc.index_type.trim());
    let _ = writeln!(out, "- **Uniqueness:** {}", doc.uniqueness.trim());
    if let Some(st) = &doc.status {
        let _ = writeln!(out, "- **Status:** {}", st.trim());
    }
    out.push('\n');

    out.push_str("## Columns\n\n");
    if doc.columns.is_empty() {
        out.push_str("*None*\n\n");
    } else {
        out.push_str("| Position | Column | Order |\n");
        out.push_str("|---|---|---|\n");
        let mut sorted = doc.columns.clone();
        sorted.sort_by_key(|c| c.position);
        for col in sorted {
            let order_str = col.order.as_deref().unwrap_or("ASC");
            let _ = writeln!(
                out,
                "| {} | {} | {} |",
                col.position,
                escape_markdown_table_cell(&col.name),
                escape_markdown_table_cell(order_str),
            );
        }
        out.push('\n');
    }

    out.push_str("## Relationships\n\n");
    render_relationship_links_section(&mut out, &doc.relationships);

    let ddl_file = doc.ddl_file_name.as_deref().unwrap_or("index.sql");
    out.push_str("## DDL\n\n");
    let _ = writeln!(out, "[{ddl_file}](./{ddl_file})");

    normalize_line_endings(&out)
}

/// Renders a trigger's structural documentation (`trigger.md`).
pub fn render_trigger_md(doc: &TriggerDoc) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "# {}", doc.name.trim());
    out.push('\n');

    render_description_section(&mut out, doc.comment.as_deref());

    out.push_str("## Details\n\n");
    let _ = writeln!(out, "- **Base Object:** {}", doc.base_object_name.trim());
    let _ = writeln!(out, "- **Base Type:** {}", doc.base_object_type.trim());
    let _ = writeln!(out, "- **Event:** {}", doc.triggering_event.trim());
    let _ = writeln!(out, "- **Timing:** {}", doc.trigger_type.trim());
    if let Some(st) = &doc.status {
        let _ = writeln!(out, "- **Status:** {}", st.trim());
    }
    out.push('\n');

    out.push_str("## Dependencies\n\n");
    render_dependencies_table(&mut out, &doc.dependencies);

    out.push_str("## Relationships\n\n");
    render_relationship_links_section(&mut out, &doc.relationships);

    let ddl_file = doc.ddl_file_name.as_deref().unwrap_or("trigger.sql");
    out.push_str("## DDL\n\n");
    let _ = writeln!(out, "[{ddl_file}](./{ddl_file})");

    normalize_line_endings(&out)
}

/// Renders a synonym's structural documentation (`synonym.md`).
pub fn render_synonym_md(doc: &SynonymDoc) -> String {
    let mut out = String::new();

    let _ = writeln!(out, "# {}", doc.name.trim());
    out.push('\n');

    render_description_section(&mut out, doc.comment.as_deref());

    out.push_str("## Details\n\n");
    let _ = writeln!(out, "- **Owner:** {}", doc.owner.trim());
    if let Some(to) = &doc.target_owner {
        let _ = writeln!(out, "- **Target Owner:** {}", to.trim());
    }
    let _ = writeln!(out, "- **Target Object:** {}", doc.target_name.trim());
    if let Some(tt) = &doc.target_type {
        let _ = writeln!(out, "- **Target Type:** {}", tt.trim());
    }
    let scope_str = if doc.is_public { "PUBLIC" } else { "PRIVATE" };
    let _ = writeln!(out, "- **Scope:** {scope_str}");
    out.push('\n');

    out.push_str("## Relationships\n\n");
    render_relationship_links_section(&mut out, &doc.relationships);

    let ddl_file = doc.ddl_file_name.as_deref().unwrap_or("synonym.sql");
    out.push_str("## DDL\n\n");
    let _ = writeln!(out, "[{ddl_file}](./{ddl_file})");

    normalize_line_endings(&out)
}

// -----------------------------------------------------------------------------
// Helper Formatters
// -----------------------------------------------------------------------------

/// Renders `## Description`.
///
/// Follows FRD.md §21: No inference of business semantics.
/// If `comment` is `None` or whitespace-only, renders an empty section without fabricated text.
fn render_description_section(out: &mut String, comment: Option<&str>) {
    out.push_str("## Description\n\n");
    if let Some(c) = comment {
        let trimmed = c.trim();
        if !trimmed.is_empty() {
            let normalized = normalize_line_endings(trimmed);
            let _ = writeln!(out, "{normalized}");
            out.push('\n');
        }
    }
}

/// Renders the `## Relationships` section list.
fn render_relationship_links_section(out: &mut String, links: &[RelationshipLinkDoc]) {
    if links.is_empty() {
        out.push_str("*None*\n\n");
        return;
    }

    let mut sorted = links.to_vec();
    sorted.sort_by(|a, b| a.target_name.cmp(&b.target_name));

    for link in sorted {
        let target = link.target_name.trim();
        let file = link.target_file_name.trim();
        if let Some(rel_type) = &link.relationship_type {
            let _ = writeln!(out, "- [{target}](./relationships/{file}) ({})", rel_type.trim());
        } else {
            let _ = writeln!(out, "- [{target}](./relationships/{file})");
        }
    }
    out.push('\n');
}

/// Renders a dependencies table.
fn render_dependencies_table(out: &mut String, deps: &[DependencyDoc]) {
    if deps.is_empty() {
        out.push_str("*None*\n\n");
        return;
    }

    out.push_str("| Name | Type | Owner |\n");
    out.push_str("|---|---|---|\n");

    let mut sorted = deps.to_vec();
    sorted.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.owner.cmp(&b.owner)));

    for dep in sorted {
        let owner_str = dep.owner.as_deref().unwrap_or("");
        let _ = writeln!(
            out,
            "| {} | {} | {} |",
            escape_markdown_table_cell(&dep.name),
            escape_markdown_table_cell(&dep.object_type),
            escape_markdown_table_cell(owner_str),
        );
    }
    out.push('\n');
}

/// Renders a parameters table for subprograms.
fn render_parameters_table(out: &mut String, params: &[ParameterDoc]) {
    if params.is_empty() {
        out.push_str("*None*\n\n");
        return;
    }

    out.push_str("| Name | Type | Direction | Default |\n");
    out.push_str("|---|---|---|---|\n");

    let mut sorted = params.to_vec();
    sorted.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.name.cmp(&b.name)));

    for p in sorted {
        let def_str = p.default_value.as_deref().unwrap_or("");
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} |",
            escape_markdown_table_cell(&p.name),
            escape_markdown_table_cell(&p.data_type),
            escape_markdown_table_cell(&p.direction),
            escape_markdown_table_cell(def_str),
        );
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_table_md_exact_headings_and_order() {
        let doc = TableDoc {
            owner: "MY_SCHEMA".to_string(),
            name: "INVENTORY_LEDGER".to_string(),
            comment: Some("Movement history".to_string()),
            columns: vec![
                ColumnDoc {
                    name: "ID".to_string(),
                    data_type: "NUMBER(10)".to_string(),
                    nullable: false,
                    comment: Some("Identifier".to_string()),
                    position: Some(1),
                    default_value: None,
                },
                ColumnDoc {
                    name: "PRODUCT_CODE".to_string(),
                    data_type: "VARCHAR2(50)".to_string(),
                    nullable: true,
                    comment: None,
                    position: Some(2),
                    default_value: None,
                },
            ],
            constraints: vec![ConstraintDoc {
                name: "PK_INVENTORY_LEDGER".to_string(),
                constraint_type: "Primary Key".to_string(),
                columns: vec!["ID".to_string()],
                details: None,
                status: Some("ENABLED".to_string()),
            }],
            indexes: vec![IndexSummaryDoc {
                name: "IDX_LEDGER_DATE".to_string(),
                index_type: "NORMAL".to_string(),
                columns: vec!["MOVEMENT_DATE".to_string()],
                status: Some("VALID".to_string()),
            }],
            triggers: vec![TriggerSummaryDoc {
                name: "TRG_LEDGER_AUDIT".to_string(),
                event: "INSERT OR UPDATE".to_string(),
                timing: "BEFORE EACH ROW".to_string(),
                status: Some("ENABLED".to_string()),
            }],
            relationships: vec![RelationshipLinkDoc {
                target_name: "PRODUCTS".to_string(),
                target_file_name: "PRODUCTS.md".to_string(),
                relationship_type: None,
            }],
            ddl_file_name: None,
        };

        let rendered = render_table_md(&doc);

        // Verify exact heading presence and order
        let h_title = rendered.find("# INVENTORY_LEDGER\n").unwrap();
        let h_desc = rendered.find("## Description\n").unwrap();
        let h_cols = rendered.find("## Columns\n").unwrap();
        let h_cons = rendered.find("## Constraints\n").unwrap();
        let h_idx = rendered.find("## Indexes\n").unwrap();
        let h_trg = rendered.find("## Triggers\n").unwrap();
        let h_rel = rendered.find("## Relationships\n").unwrap();
        let h_ddl = rendered.find("## DDL\n").unwrap();

        assert!(h_title < h_desc);
        assert!(h_desc < h_cols);
        assert!(h_cols < h_cons);
        assert!(h_cons < h_idx);
        assert!(h_idx < h_trg);
        assert!(h_trg < h_rel);
        assert!(h_rel < h_ddl);

        // Verify DDL link
        assert!(rendered.contains("[table.sql](./table.sql)"));
        // Verify description content
        assert!(rendered.contains("Movement history\n"));
        // Verify columns content
        assert!(rendered.contains("| ID | NUMBER(10) | N | Identifier |"));
        assert!(rendered.contains("| PRODUCT_CODE | VARCHAR2(50) | Y | |"));
        // Verify relationship link
        assert!(rendered.contains("- [PRODUCTS](./relationships/PRODUCTS.md)"));
    }

    #[test]
    fn test_table_md_empty_comment_no_inferred_business_semantics() {
        let doc = TableDoc {
            owner: "MY_SCHEMA".to_string(),
            name: "INVENTORY_LEDGER".to_string(),
            comment: None,
            columns: vec![],
            constraints: vec![],
            indexes: vec![],
            triggers: vec![],
            relationships: vec![],
            ddl_file_name: None,
        };

        let rendered = render_table_md(&doc);

        // Must contain "## Description\n\n## Columns" with no inferred text
        assert!(rendered.contains("## Description\n\n## Columns"));
        assert!(!rendered.contains("No description"));
        assert!(!rendered.contains("None"));
    }

    #[test]
    fn test_package_md_spec_and_body_ddl_links() {
        let doc = PackageDoc {
            owner: "MY_SCHEMA".to_string(),
            name: "PKG_INVENTORY".to_string(),
            comment: None,
            subprograms: vec![PackageSubprogramDoc {
                name: "CALC_BALANCE".to_string(),
                subprogram_type: "FUNCTION".to_string(),
                description: None,
            }],
            dependencies: vec![],
            relationships: vec![],
            spec_file_name: Some("spec.sql".to_string()),
            body_file_name: Some("body.sql".to_string()),
        };

        let rendered = render_package_md(&doc);
        assert!(rendered.contains("- [spec.sql](./spec.sql)"));
        assert!(rendered.contains("- [body.sql](./body.sql)"));
    }

    #[test]
    fn test_markdown_table_escaping() {
        let raw = "Price | Discount\nLine 2";
        let escaped = escape_markdown_table_cell(raw);
        assert_eq!(escaped, r"Price \| Discount<br>Line 2");
    }
}
