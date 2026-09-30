//! Deterministic atomic relationship Markdown rendering.
//!
//! Generates atomic relationship documents according to:
//! - SRS.md §12 (Relationship Model: physical vs business relationships)
//! - SRS.md §13 (Output Layout: `tables/<TABLE>/relationships/<TARGET>.md`)
//! - FRD.md §9 (Relationship Document Format)
//! - FRD.md §20 (Agent-Oriented Requirements: explicit, human and machine-readable)

use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

use super::sql::normalize_line_endings;

/// Represents an atomic relationship between a source schema object and a target object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relationship {
    /// Schema owner of the source object (e.g. "MY_SCHEMA").
    pub source_owner: String,
    /// Identifier of the source object (e.g. "INVENTORY_LEDGER").
    pub source_name: String,
    /// Object family/type of the source object (e.g. "Table", "View", "Package").
    pub source_type: String,
    /// Columns participating from the source object, if applicable.
    pub source_columns: Vec<String>,
    /// Schema owner of the target object (e.g. "MY_SCHEMA").
    pub target_owner: String,
    /// Identifier of the target object (e.g. "PRODUCTS").
    pub target_name: String,
    /// Object family/type of the target object (e.g. "Table", "View").
    pub target_type: String,
    /// Columns participating from the target object, if applicable.
    pub target_columns: Vec<String>,
    /// Classification of the relationship (e.g. "Foreign key", "View dependency", "Package dependency", "Trigger target").
    pub relationship_type: String,
    /// Optional constraint identifier enforcing this relationship (e.g. "FK_LEDGER_PRODUCT").
    pub constraint_name: Option<String>,
    /// Optional additional metadata (e.g. "ON DELETE CASCADE", "VALID").
    pub details: Option<String>,
}

impl Relationship {
    /// Creates a new physical foreign key relationship.
    pub fn foreign_key(
        source_owner: impl Into<String>,
        source_name: impl Into<String>,
        source_columns: Vec<String>,
        target_owner: impl Into<String>,
        target_name: impl Into<String>,
        target_columns: Vec<String>,
        constraint_name: Option<String>,
    ) -> Self {
        Self {
            source_owner: source_owner.into(),
            source_name: source_name.into(),
            source_type: "Table".to_string(),
            source_columns,
            target_owner: target_owner.into(),
            target_name: target_name.into(),
            target_type: "Table".to_string(),
            target_columns,
            relationship_type: "Foreign key".to_string(),
            constraint_name,
            details: None,
        }
    }

    /// Creates a new dependency relationship (e.g. view or PL/SQL dependency).
    pub fn dependency(
        source_owner: impl Into<String>,
        source_name: impl Into<String>,
        source_type: impl Into<String>,
        target_owner: impl Into<String>,
        target_name: impl Into<String>,
        target_type: impl Into<String>,
        relationship_type: impl Into<String>,
    ) -> Self {
        Self {
            source_owner: source_owner.into(),
            source_name: source_name.into(),
            source_type: source_type.into(),
            source_columns: Vec::new(),
            target_owner: target_owner.into(),
            target_name: target_name.into(),
            target_type: target_type.into(),
            target_columns: Vec::new(),
            relationship_type: relationship_type.into(),
            constraint_name: None,
            details: None,
        }
    }
}

/// Renders a single atomic relationship into a Markdown document.
///
/// Follows FRD.md §9:
/// ```markdown
/// # Relationship: INVENTORY_LEDGER → PRODUCTS
///
/// ## Type
///
/// Foreign key
///
/// ## Source
///
/// - Table: INVENTORY_LEDGER
/// - Column: PRODUCT_CODE
///
/// ## Target
///
/// - Table: PRODUCTS
/// - Column: PRODUCT_CODE
///
/// ## Constraint
///
/// FK_LEDGER_PRODUCT
/// ```
pub fn render_relationship(rel: &Relationship) -> String {
    let mut doc = String::new();

    // Title: # Relationship: SOURCE → TARGET
    let _ = writeln!(doc, "# Relationship: {} → {}", rel.source_name.trim(), rel.target_name.trim());
    doc.push('\n');

    // ## Type
    doc.push_str("## Type\n\n");
    let _ = writeln!(doc, "{}", rel.relationship_type.trim());
    doc.push('\n');

    // ## Source
    doc.push_str("## Source\n\n");
    let source_type = if rel.source_type.trim().is_empty() {
        "Object"
    } else {
        rel.source_type.trim()
    };
    let _ = writeln!(doc, "- {}: {}", source_type, rel.source_name.trim());
    format_columns(&mut doc, &rel.source_columns);
    doc.push('\n');

    // ## Target
    doc.push_str("## Target\n\n");
    let target_type = if rel.target_type.trim().is_empty() {
        "Object"
    } else {
        rel.target_type.trim()
    };
    let _ = writeln!(doc, "- {}: {}", target_type, rel.target_name.trim());
    format_columns(&mut doc, &rel.target_columns);
    doc.push('\n');

    // ## Constraint (if present)
    if let Some(constraint) = &rel.constraint_name {
        let trimmed = constraint.trim();
        if !trimmed.is_empty() {
            doc.push_str("## Constraint\n\n");
            let _ = writeln!(doc, "{trimmed}");
            doc.push('\n');
        }
    }

    // ## Details (if present)
    if let Some(details) = &rel.details {
        let trimmed = details.trim();
        if !trimmed.is_empty() {
            doc.push_str("## Details\n\n");
            let _ = writeln!(doc, "{trimmed}");
            doc.push('\n');
        }
    }

    normalize_line_endings(&doc)
}

/// Formats column entries for Source or Target sections.
fn format_columns(doc: &mut String, cols: &[String]) {
    match cols.len() {
        0 => {}
        1 => {
            let _ = writeln!(doc, "- Column: {}", cols[0].trim());
        }
        _ => {
            let col_list = cols
                .iter()
                .map(|c| c.trim().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(doc, "- Columns: {col_list}");
        }
    }
}

/// Renders multiple relationships between the same source and target into a single atomic target document.
///
/// When there is exactly one relationship, the output is identical to [`render_relationship`].
/// When there are multiple relationships (e.g. multiple distinct foreign key constraints between
/// the same two tables), this combines them deterministically into distinct sub-sections.
pub fn render_target_relationships(source_name: &str, target_name: &str, rels: &[Relationship]) -> String {
    if rels.is_empty() {
        let mut doc = String::new();
        let _ = writeln!(doc, "# Relationship: {} → {}\n", source_name.trim(), target_name.trim());
        doc.push_str("*No active relationships defined.*\n");
        return normalize_line_endings(&doc);
    }

    if rels.len() == 1 {
        return render_relationship(&rels[0]);
    }

    // Multiple relationships between the same pair
    let mut doc = String::new();
    let _ = writeln!(doc, "# Relationship: {} → {}", source_name.trim(), target_name.trim());
    doc.push('\n');

    // Sort relationships deterministically by constraint_name or relationship_type
    let mut sorted_rels = rels.to_vec();
    sorted_rels.sort_by(|a, b| {
        a.constraint_name
            .cmp(&b.constraint_name)
            .then_with(|| a.relationship_type.cmp(&b.relationship_type))
            .then_with(|| a.source_columns.cmp(&b.source_columns))
    });

    for (idx, rel) in sorted_rels.iter().enumerate() {
        let title = rel
            .constraint_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(rel.relationship_type.as_str());

        let _ = writeln!(doc, "## Definition {}: {}", idx + 1, title.trim());
        doc.push('\n');

        let _ = writeln!(doc, "- **Type:** {}", rel.relationship_type.trim());
        let source_type = if rel.source_type.trim().is_empty() { "Object" } else { rel.source_type.trim() };
        let _ = writeln!(doc, "- **Source {}:** {}", source_type, rel.source_name.trim());
        if !rel.source_columns.is_empty() {
            let _ = writeln!(doc, "- **Source Columns:** {}", rel.source_columns.join(", "));
        }

        let target_type = if rel.target_type.trim().is_empty() { "Object" } else { rel.target_type.trim() };
        let _ = writeln!(doc, "- **Target {}:** {}", target_type, rel.target_name.trim());
        if !rel.target_columns.is_empty() {
            let _ = writeln!(doc, "- **Target Columns:** {}", rel.target_columns.join(", "));
        }

        if let Some(c) = &rel.constraint_name {
            let trimmed = c.trim();
            if !trimmed.is_empty() {
                let _ = writeln!(doc, "- **Constraint:** {trimmed}");
            }
        }
        if let Some(d) = &rel.details {
            let trimmed = d.trim();
            if !trimmed.is_empty() {
                let _ = writeln!(doc, "- **Details:** {trimmed}");
            }
        }
        doc.push('\n');
    }

    normalize_line_endings(&doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_single_foreign_key_matches_frd_spec() {
        let rel = Relationship {
            source_owner: "MY_SCHEMA".to_string(),
            source_name: "INVENTORY_LEDGER".to_string(),
            source_type: "Table".to_string(),
            source_columns: vec!["PRODUCT_CODE".to_string()],
            target_owner: "MY_SCHEMA".to_string(),
            target_name: "PRODUCTS".to_string(),
            target_type: "Table".to_string(),
            target_columns: vec!["PRODUCT_CODE".to_string()],
            relationship_type: "Foreign key".to_string(),
            constraint_name: Some("FK_LEDGER_PRODUCT".to_string()),
            details: None,
        };

        let rendered = render_relationship(&rel);
        let expected = "# Relationship: INVENTORY_LEDGER → PRODUCTS\n\n\
                        ## Type\n\n\
                        Foreign key\n\n\
                        ## Source\n\n\
                        - Table: INVENTORY_LEDGER\n\
                        - Column: PRODUCT_CODE\n\n\
                        ## Target\n\n\
                        - Table: PRODUCTS\n\
                        - Column: PRODUCT_CODE\n\n\
                        ## Constraint\n\n\
                        FK_LEDGER_PRODUCT\n\n";

        assert_eq!(rendered, expected);
        assert!(!rendered.contains("\r"));
    }

    #[test]
    fn test_render_composite_columns() {
        let rel = Relationship {
            source_owner: "MY_SCHEMA".to_string(),
            source_name: "ORDER_ITEMS".to_string(),
            source_type: "Table".to_string(),
            source_columns: vec!["COMPANY_ID".to_string(), "ORDER_ID".to_string()],
            target_owner: "MY_SCHEMA".to_string(),
            target_name: "ORDERS".to_string(),
            target_type: "Table".to_string(),
            target_columns: vec!["COMPANY_ID".to_string(), "ORDER_ID".to_string()],
            relationship_type: "Foreign key".to_string(),
            constraint_name: Some("FK_ITEMS_ORDERS".to_string()),
            details: Some("ON DELETE CASCADE".to_string()),
        };

        let rendered = render_relationship(&rel);
        assert!(rendered.contains("- Columns: COMPANY_ID, ORDER_ID\n"));
        assert!(rendered.contains("## Details\n\nON DELETE CASCADE\n"));
    }

    #[test]
    fn test_render_view_dependency() {
        let rel = Relationship::dependency(
            "MY_SCHEMA",
            "V_INVENTORY_SUMMARY",
            "View",
            "MY_SCHEMA",
            "INVENTORY_LEDGER",
            "Table",
            "View dependency",
        );

        let rendered = render_relationship(&rel);
        assert!(rendered.contains("# Relationship: V_INVENTORY_SUMMARY → INVENTORY_LEDGER"));
        assert!(rendered.contains("## Type\n\nView dependency\n"));
        assert!(rendered.contains("- View: V_INVENTORY_SUMMARY\n"));
        assert!(rendered.contains("- Table: INVENTORY_LEDGER\n"));
        assert!(!rendered.contains("## Constraint"));
    }

    #[test]
    fn test_render_target_multiple_relationships() {
        let rel1 = Relationship::foreign_key(
            "MY_SCHEMA",
            "INVENTORY_LEDGER",
            vec!["PRODUCT_CODE_MAIN".to_string()],
            "MY_SCHEMA",
            "PRODUCTS",
            vec!["PRODUCT_CODE".to_string()],
            Some("FK_LEDGER_MAIN".to_string()),
        );
        let rel2 = Relationship::foreign_key(
            "MY_SCHEMA",
            "INVENTORY_LEDGER",
            vec!["PRODUCT_CODE_ALT".to_string()],
            "MY_SCHEMA",
            "PRODUCTS",
            vec!["PRODUCT_CODE".to_string()],
            Some("FK_LEDGER_ALT".to_string()),
        );

        let rendered = render_target_relationships("INVENTORY_LEDGER", "PRODUCTS", &[rel1, rel2]);
        assert!(rendered.contains("# Relationship: INVENTORY_LEDGER → PRODUCTS"));
        assert!(rendered.contains("## Definition 1: FK_LEDGER_ALT"));
        assert!(rendered.contains("## Definition 2: FK_LEDGER_MAIN"));
    }
}
