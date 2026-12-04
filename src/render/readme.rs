//! Top-level `schema/README.md` index renderer.
//!
//! Generates the top-level schema index according to:
//! - SRS.md §15 (README / Index Generation)
//! - SRS.md §21 (Determinism Requirements: collections ordered deterministically)
//! - FRD.md §10 (Top-Level Index)
//! - FRD.md §20 (Agent-Oriented Requirements: low-cost entry point, relative links)

use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

use super::sql::normalize_line_endings;

/// Represents summary and entry information for the top-level schema index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SchemaIndex {
    /// Database / service identifier or connection name (e.g. "ERP").
    pub source: String,
    /// Schema owner identifier (e.g. "MY_SCHEMA").
    pub owner: String,
    /// Optional ISO 8601 extraction timestamp (e.g. "2026-09-30T14:14:50Z").
    pub extraction_timestamp: Option<String>,
    /// Table names (or sanitized paths) extracted.
    pub tables: Vec<String>,
    /// View names extracted.
    pub views: Vec<String>,
    /// Function names extracted.
    pub functions: Vec<String>,
    /// Procedure names extracted.
    pub procedures: Vec<String>,
    /// Package names extracted.
    pub packages: Vec<String>,
    /// Index names extracted.
    pub indexes: Vec<String>,
    /// Trigger names extracted.
    pub triggers: Vec<String>,
    /// Synonym names extracted.
    pub synonyms: Vec<String>,
}

impl SchemaIndex {
    /// Returns the total count of all extracted objects across all families.
    pub fn total_count(&self) -> usize {
        self.tables.len()
            + self.views.len()
            + self.functions.len()
            + self.procedures.len()
            + self.packages.len()
            + self.indexes.len()
            + self.triggers.len()
            + self.synonyms.len()
    }
}

/// Renders the top-level `schema/README.md` index.
///
/// Features:
/// 1. Extraction source, owner, and timestamp header.
/// 2. Deterministic summary counts table with grand total.
/// 3. Comprehensive object index categorized by object family.
/// 4. Alphabetically sorted object links for guaranteed determinism.
/// 5. Relative markdown links to individual object documentation files.
/// 6. Strictly Unix LF line endings (`\n`).
pub fn render_schema_readme(index: &SchemaIndex) -> String {
    let mut doc = String::new();

    // Top Header
    doc.push_str("# Oracle Schema\n\n");

    let source = if index.source.trim().is_empty() {
        "Unknown"
    } else {
        index.source.trim()
    };
    let owner = if index.owner.trim().is_empty() {
        "Unknown"
    } else {
        index.owner.trim()
    };

    let _ = writeln!(doc, "- **Source:** {source}");
    let _ = writeln!(doc, "- **Owner:** {owner}");

    if let Some(ts) = &index.extraction_timestamp {
        let trimmed_ts = ts.trim();
        if !trimmed_ts.is_empty() {
            let _ = writeln!(doc, "- **Extraction Timestamp:** {trimmed_ts}");
        }
    }
    doc.push('\n');

    // Summary Counts Table
    doc.push_str("## Summary\n\n");
    doc.push_str("| Object Type | Count |\n");
    doc.push_str("|---|---|\n");

    let _ = writeln!(doc, "| Tables | {} |", index.tables.len());
    let _ = writeln!(doc, "| Views | {} |", index.views.len());
    let _ = writeln!(doc, "| Functions | {} |", index.functions.len());
    let _ = writeln!(doc, "| Procedures | {} |", index.procedures.len());
    let _ = writeln!(doc, "| Packages | {} |", index.packages.len());
    let _ = writeln!(doc, "| Indexes | {} |", index.indexes.len());
    let _ = writeln!(doc, "| Triggers | {} |", index.triggers.len());
    let _ = writeln!(doc, "| Synonyms | {} |", index.synonyms.len());
    let _ = writeln!(doc, "| **Total** | **{}** |", index.total_count());
    doc.push('\n');

    // Objects Section
    doc.push_str("## Objects\n\n");

    render_family_section(&mut doc, "Tables", &index.tables, "tables", "table.md");
    render_family_section(&mut doc, "Views", &index.views, "views", "view.md");
    render_family_section(&mut doc, "Functions", &index.functions, "functions", "function.md");
    render_family_section(&mut doc, "Procedures", &index.procedures, "procedures", "procedure.md");
    render_family_section(&mut doc, "Packages", &index.packages, "packages", "package.md");
    render_family_section(&mut doc, "Indexes", &index.indexes, "indexes", "index.md");
    render_family_section(&mut doc, "Triggers", &index.triggers, "triggers", "trigger.md");
    render_family_section(&mut doc, "Synonyms", &index.synonyms, "synonyms", "synonym.md");

    normalize_line_endings(&doc)
}

/// Renders an individual object family subsection with sorted relative markdown links.
fn render_family_section(
    doc: &mut String,
    title: &str,
    items: &[String],
    folder: &str,
    doc_file_name: &str,
) {
    let _ = writeln!(doc, "### {title}\n");

    if items.is_empty() {
        doc.push_str("*None*\n\n");
        return;
    }

    // Sort items deterministically
    let mut sorted = items.to_vec();
    sorted.sort();

    for item in sorted {
        let trimmed = item.trim();
        let _ = writeln!(doc, "- [{trimmed}]({folder}/{trimmed}/{doc_file_name})");
    }
    doc.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_render_schema_readme_counts_and_links() {
        let index = SchemaIndex {
            source: "ERP".to_string(),
            owner: "MY_SCHEMA".to_string(),
            extraction_timestamp: Some("2026-09-30T14:14:50Z".to_string()),
            tables: vec!["PRODUCTS".to_string(), "INVENTORY_LEDGER".to_string()],
            views: vec!["V_INVENTORY_SUMMARY".to_string()],
            functions: vec!["FN_TAX".to_string()],
            procedures: vec!["PR_SYNC".to_string()],
            packages: vec!["PKG_INVENTORY".to_string()],
            indexes: vec!["IDX_LEDGER".to_string()],
            triggers: vec!["TRG_AUDIT".to_string()],
            synonyms: vec![],
        };

        let rendered = render_schema_readme(&index);

        // Header check
        assert!(rendered.contains("# Oracle Schema\n"));
        assert!(rendered.contains("- **Source:** ERP\n"));
        assert!(rendered.contains("- **Owner:** MY_SCHEMA\n"));
        assert!(rendered.contains("- **Extraction Timestamp:** 2026-09-30T14:14:50Z\n"));

        // Summary table check
        assert!(rendered.contains("| Tables | 2 |"));
        assert!(rendered.contains("| Views | 1 |"));
        assert!(rendered.contains("| Functions | 1 |"));
        assert!(rendered.contains("| Procedures | 1 |"));
        assert!(rendered.contains("| Packages | 1 |"));
        assert!(rendered.contains("| Indexes | 1 |"));
        assert!(rendered.contains("| Triggers | 1 |"));
        assert!(rendered.contains("| Synonyms | 0 |"));
        assert!(rendered.contains("| **Total** | **8** |"));

        // Deterministic sorting check: INVENTORY_LEDGER before PRODUCTS
        let pos_ledger = rendered.find("- [INVENTORY_LEDGER](tables/INVENTORY_LEDGER/table.md)").unwrap();
        let pos_products = rendered.find("- [PRODUCTS](tables/PRODUCTS/table.md)").unwrap();
        assert!(pos_ledger < pos_products);

        // Relative links check
        assert!(rendered.contains("- [V_INVENTORY_SUMMARY](views/V_INVENTORY_SUMMARY/view.md)"));
        assert!(rendered.contains("- [PKG_INVENTORY](packages/PKG_INVENTORY/package.md)"));

        // Empty family check
        assert!(rendered.contains("### Synonyms\n\n*None*\n"));

        // LF check
        assert!(!rendered.contains("\r"));
    }
}
