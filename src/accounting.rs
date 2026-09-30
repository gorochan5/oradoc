//! Error accounting and extraction summary for `oradoc`.
//!
//! Provides structured error tracking, failure accounting, deterministic summary reporting,
//! and exit code resolution conforming to:
//! - SRS.md §18 (Logging & Extraction Summary)
//! - SRS.md §19 (Error Handling & Contextual Propagation)
//! - FRD.md §13 (Failure Behaviour: Object-level, Initialization, and Output failures)
//! - FRD.md §14 (Extraction Summary console table format and process status)
//! - FRD.md §15 (Logging Requirements & structured attributes)

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt;
use nu_ansi_term::Color;
use serde::{Deserialize, Serialize};

pub use crate::model::{ObjectKey, ObjectType};

/// Represents an object-level failure encountered during discovery, metadata query,
/// DDL extraction, or file generation.
///
/// Conforms to SRS.md §19:
/// "Errors should identify:
/// - operation;
/// - object type;
/// - object name;
/// - schema;
/// - Oracle operation, when relevant."
///
/// And FRD.md §13:
/// "If one object fails:
/// 1. Log the object identity.
/// 2. Log the Oracle operation.
/// 3. Record the failure.
/// 4. Continue with independent objects."
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectError {
    /// The high-level operation during which the failure occurred
    /// (e.g. "extract_ddl", "query_metadata", "render_markdown", "write_file").
    pub operation: String,
    /// The Oracle object type (Table, View, Procedure, etc.).
    pub object_type: ObjectType,
    /// Canonical identity (owner, name) of the database object.
    pub object_key: ObjectKey,
    /// Detailed error message or causal chain explanation.
    pub details: String,
    /// The specific Oracle operation if applicable (e.g. `DBMS_METADATA.GET_DDL`).
    pub oracle_operation: Option<String>,
}

impl ObjectError {
    /// Constructs a new `ObjectError` without a specific Oracle operation.
    #[must_use]
    pub fn new(
        operation: impl Into<String>,
        object_type: ObjectType,
        object_key: ObjectKey,
        details: impl Into<String>,
    ) -> Self {
        Self {
            operation: operation.into(),
            object_type,
            object_key,
            details: details.into(),
            oracle_operation: None,
        }
    }

    /// Constructs a new `ObjectError` capturing an explicit Oracle operation.
    #[must_use]
    pub fn with_oracle_op(
        operation: impl Into<String>,
        object_type: ObjectType,
        object_key: ObjectKey,
        oracle_operation: impl Into<String>,
        details: impl Into<String>,
    ) -> Self {
        Self {
            operation: operation.into(),
            object_type,
            object_key,
            details: details.into(),
            oracle_operation: Some(oracle_operation.into()),
        }
    }

    /// Constructs an `ObjectError` from any standard error implementing `Display`.
    #[must_use]
    pub fn from_error<E: fmt::Display>(
        operation: impl Into<String>,
        object_type: ObjectType,
        object_key: ObjectKey,
        error: E,
    ) -> Self {
        Self::new(operation, object_type, object_key, error.to_string())
    }

    /// Returns the object owner/schema.
    #[must_use]
    pub fn schema(&self) -> &str {
        &self.object_key.owner
    }

    /// Returns the object name.
    #[must_use]
    pub fn object_name(&self) -> &str {
        &self.object_key.name
    }
}

impl fmt::Display for ObjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(ref oracle_op) = self.oracle_operation {
            write!(
                f,
                "[{}] Failed {} on {} (oracle_op: {}): {}",
                self.object_type, self.operation, self.object_key, oracle_op, self.details
            )
        } else {
            write!(
                f,
                "[{}] Failed {} on {}: {}",
                self.object_type, self.operation, self.object_key, self.details
            )
        }
    }
}

impl std::error::Error for ObjectError {}

/// Tracks discovery, extraction, filtering, and failure statistics across all schema objects.
///
/// Conforms to SRS.md §18, §19 and FRD.md §14.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractionSummary {
    /// Total number of database objects discovered across all enabled families.
    pub discovered: usize,
    /// Total number of objects successfully extracted and generated.
    pub extracted: usize,
    /// Total number of objects skipped (e.g. excluded by filter rules).
    pub skipped: usize,
    /// Object-level failures recorded during extraction.
    pub failed: Vec<ObjectError>,
    /// Number of tables successfully extracted.
    pub tables: usize,
    /// Number of views successfully extracted.
    pub views: usize,
    /// Number of standalone functions successfully extracted.
    pub functions: usize,
    /// Number of standalone procedures successfully extracted.
    pub procedures: usize,
    /// Number of packages successfully extracted.
    pub packages: usize,
    /// Number of indexes successfully extracted.
    pub indexes: usize,
    /// Number of triggers successfully extracted.
    pub triggers: usize,
    /// Number of synonyms successfully extracted.
    pub synonyms: usize,
    /// Generic per-type counts for all extracted objects.
    pub by_type: BTreeMap<ObjectType, usize>,
}

impl Default for ExtractionSummary {
    fn default() -> Self {
        Self::new()
    }
}

impl ExtractionSummary {
    /// Creates an empty `ExtractionSummary`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            discovered: 0,
            extracted: 0,
            skipped: 0,
            failed: Vec::new(),
            tables: 0,
            views: 0,
            functions: 0,
            procedures: 0,
            packages: 0,
            indexes: 0,
            triggers: 0,
            synonyms: 0,
            by_type: BTreeMap::new(),
        }
    }

    /// Records newly discovered objects.
    pub fn record_discovered(&mut self, count: usize) {
        self.discovered += count;
    }

    /// Records a successfully extracted object of the specified type.
    pub fn record_extracted(&mut self, obj_type: ObjectType) {
        self.extracted += 1;
        *self.by_type.entry(obj_type).or_insert(0) += 1;
        match obj_type {
            ObjectType::Table => self.tables += 1,
            ObjectType::View => self.views += 1,
            ObjectType::Function => self.functions += 1,
            ObjectType::Procedure => self.procedures += 1,
            ObjectType::Package | ObjectType::PackageSpec | ObjectType::PackageBody => {
                self.packages += 1;
            }
            ObjectType::Index => self.indexes += 1,
            ObjectType::Trigger => self.triggers += 1,
            ObjectType::Synonym => self.synonyms += 1,
        }
    }

    /// Records an object skipped by filter rules or configuration.
    pub fn record_skipped(&mut self) {
        self.skipped += 1;
    }

    /// Records multiple skipped objects.
    pub fn record_skipped_n(&mut self, count: usize) {
        self.skipped += count;
    }

    /// Records an object extraction failure.
    pub fn record_failure(&mut self, error: ObjectError) {
        self.failed.push(error);
    }

    /// Alias for `record_failure`.
    pub fn add_error(&mut self, error: ObjectError) {
        self.record_failure(error);
    }

    /// Sets explicit extracted count for a specific object type.
    pub fn set_count(&mut self, obj_type: ObjectType, count: usize) {
        self.by_type.insert(obj_type, count);
        match obj_type {
            ObjectType::Table => self.tables = count,
            ObjectType::View => self.views = count,
            ObjectType::Function => self.functions = count,
            ObjectType::Procedure => self.procedures = count,
            ObjectType::Package => self.packages = count,
            ObjectType::PackageSpec | ObjectType::PackageBody => {}
            ObjectType::Index => self.indexes = count,
            ObjectType::Trigger => self.triggers = count,
            ObjectType::Synonym => self.synonyms = count,
        }
    }

    /// Returns the count of extracted objects for the specified type.
    #[must_use]
    pub fn count_for(&self, obj_type: ObjectType) -> usize {
        match obj_type {
            ObjectType::Table => self.tables,
            ObjectType::View => self.views,
            ObjectType::Function => self.functions,
            ObjectType::Procedure => self.procedures,
            ObjectType::Package => self.packages,
            ObjectType::PackageSpec | ObjectType::PackageBody => {
                self.by_type.get(&obj_type).copied().unwrap_or(0)
            }
            ObjectType::Index => self.indexes,
            ObjectType::Trigger => self.triggers,
            ObjectType::Synonym => self.synonyms,
        }
    }

    /// Returns the total count of failed objects.
    #[must_use]
    pub fn failed_count(&self) -> usize {
        self.failed.len()
    }

    /// Returns `true` if extraction completed cleanly with zero failures.
    #[must_use]
    pub fn is_clean_success(&self) -> bool {
        self.failed.is_empty()
    }

    /// Returns `true` if extraction encountered one or more object failures.
    #[must_use]
    pub fn is_partial_failure(&self) -> bool {
        !self.failed.is_empty()
    }

    /// Resolves the process exit code based on this summary.
    #[must_use]
    pub fn exit_code(&self) -> ExitCode {
        ExitCode::resolve_summary(self)
    }

    /// Formats the console summary table according to FRD §14.
    ///
    /// When `color` is `true`, labels and totals are styled using `nu-ansi-term`.
    /// When `color` is `false`, clean plain text is emitted matching FRD §14 verbatim.
    #[must_use]
    pub fn format_table(&self, color: bool) -> String {
        let title = "Extraction completed.";
        let formatted_title = if color {
            if self.is_clean_success() {
                Color::Green.bold().paint(title).to_string()
            } else {
                Color::Yellow.bold().paint(title).to_string()
            }
        } else {
            title.to_string()
        };

        // Determine column width for numbers to preserve neat right alignment.
        // FRD §14 default alignment uses column width of at least 3 digits.
        let all_counts = [
            self.tables,
            self.views,
            self.functions,
            self.procedures,
            self.packages,
            self.indexes,
            self.triggers,
            self.synonyms,
            self.extracted,
            self.skipped,
            self.failed.len(),
        ];
        let max_val = all_counts.into_iter().max().unwrap_or(0);
        let digits = if max_val == 0 { 1 } else { max_val.ilog10() as usize + 1 };
        let num_width = digits.max(3);

        let type_rows = [
            ("Tables:", self.tables),
            ("Views:", self.views),
            ("Functions:", self.functions),
            ("Procedures:", self.procedures),
            ("Packages:", self.packages),
            ("Indexes:", self.indexes),
            ("Triggers:", self.triggers),
            ("Synonyms:", self.synonyms),
        ];

        let mut out = String::new();
        out.push_str(&formatted_title);
        out.push_str("\n\n");

        for (label, count) in type_rows {
            if color {
                let styled_label = Color::Cyan.paint(format!("{label:<12}"));
                let styled_count = Color::White.paint(format!("{count:>num_width$}"));
                out.push_str(&format!("{styled_label}{styled_count}\n"));
            } else {
                out.push_str(&format!("{label:<12}{count:>num_width$}\n"));
            }
        }

        out.push('\n');

        let summary_rows = [
            ("Extracted:", self.extracted, SummaryRowKind::Extracted),
            ("Skipped:", self.skipped, SummaryRowKind::Skipped),
            ("Failed:", self.failed.len(), SummaryRowKind::Failed),
        ];

        for (label, count, kind) in summary_rows {
            if color {
                let (styled_label, styled_count) = match kind {
                    SummaryRowKind::Extracted => (
                        Color::Green.bold().paint(format!("{label:<11}")),
                        Color::Green.bold().paint(format!("{count:>num_width$}")),
                    ),
                    SummaryRowKind::Skipped => (
                        Color::Yellow.bold().paint(format!("{label:<11}")),
                        Color::Yellow.bold().paint(format!("{count:>num_width$}")),
                    ),
                    SummaryRowKind::Failed => {
                        if count > 0 {
                            (
                                Color::Red.bold().paint(format!("{label:<11}")),
                                Color::Red.bold().paint(format!("{count:>num_width$}")),
                            )
                        } else {
                            (
                                Color::DarkGray.paint(format!("{label:<11}")),
                                Color::DarkGray.paint(format!("{count:>num_width$}")),
                            )
                        }
                    }
                };
                out.push_str(&format!("{styled_label}{styled_count}\n"));
            } else {
                out.push_str(&format!("{label:<11}{count:>num_width$}\n"));
            }
        }

        out
    }

    /// Formats detailed diagnostic lines for all recorded failures.
    #[must_use]
    pub fn format_failures(&self, color: bool) -> String {
        if self.failed.is_empty() {
            return String::new();
        }

        let mut out = String::new();
        let header = format!("Failures ({}):", self.failed.len());
        if color {
            out.push_str(&Color::Red.bold().paint(header).to_string());
        } else {
            out.push_str(&header);
        }
        out.push('\n');

        for err in &self.failed {
            if color {
                let badge = Color::Red.paint(format!("[{}]", err.object_type));
                let key = Color::Yellow.paint(err.object_key.to_string());
                let op = Color::Cyan.paint(&err.operation);
                let details = Color::White.paint(&err.details);
                if let Some(ref oracle_op) = err.oracle_operation {
                    let o_op = Color::Purple.paint(oracle_op);
                    out.push_str(&format!("  - {badge} {op} on {key} (oracle_op: {o_op}): {details}\n"));
                } else {
                    out.push_str(&format!("  - {badge} {op} on {key}: {details}\n"));
                }
            } else {
                out.push_str(&format!("  - {err}\n"));
            }
        }

        out
    }

    /// Prints the summary table to standard output with ANSI colors.
    pub fn print_summary(&self) {
        print!("{}", self.format_table(true));
        if !self.failed.is_empty() {
            eprintln!();
            eprint!("{}", self.format_failures(true));
        }
    }

    /// Prints the summary table to standard output without ANSI colors.
    pub fn print_plain_summary(&self) {
        print!("{}", self.format_table(false));
        if !self.failed.is_empty() {
            eprintln!();
            eprint!("{}", self.format_failures(false));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SummaryRowKind {
    Extracted,
    Skipped,
    Failed,
}

/// Process exit codes resolved according to FRD §13, §14 and SRS §19.
///
/// Values:
/// - `Success = 0`: Clean completion with zero failures.
/// - `PartialFailure = 1`: Extraction completed but one or more objects encountered errors.
/// - `FatalInitFailure = 2`: Configuration, OCI environment, or session pool initialization failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum ExitCode {
    /// Clean success: all discovered objects extracted without error.
    Success = 0,
    /// Partial failure: extraction finished but some objects failed.
    PartialFailure = 1,
    /// Fatal initialization failure: config, OCI runtime, or session pool failed to initialize.
    FatalInitFailure = 2,
}

impl ExitCode {
    /// Returns the integer exit code value.
    #[must_use]
    pub const fn as_i32(self) -> i32 {
        self as i32
    }

    /// Returns `true` if this exit code indicates clean success (0).
    #[must_use]
    pub const fn is_success(self) -> bool {
        matches!(self, Self::Success)
    }

    /// Returns `true` if this exit code indicates an error (1 or 2).
    #[must_use]
    pub const fn is_error(self) -> bool {
        !self.is_success()
    }

    /// Resolves the exit code from an `ExtractionSummary`.
    ///
    /// Returns:
    /// - `ExitCode::Success` (0) if `summary.failed.is_empty()`
    /// - `ExitCode::PartialFailure` (1) if `!summary.failed.is_empty()`
    #[must_use]
    pub fn resolve_summary(summary: &ExtractionSummary) -> Self {
        if summary.failed.is_empty() {
            Self::Success
        } else {
            Self::PartialFailure
        }
    }

    /// Returns fatal initialization failure (2).
    #[must_use]
    pub const fn fatal_init() -> Self {
        Self::FatalInitFailure
    }

    /// Exits the current process immediately with this exit code.
    pub fn exit_process(self) -> ! {
        std::process::exit(self.as_i32())
    }
}

impl From<ExitCode> for i32 {
    fn from(code: ExitCode) -> Self {
        code.as_i32()
    }
}

impl From<ExitCode> for std::process::ExitCode {
    fn from(code: ExitCode) -> Self {
        Self::from(code.as_i32() as u8)
    }
}

impl std::process::Termination for ExitCode {
    fn report(self) -> std::process::ExitCode {
        std::process::ExitCode::from(self)
    }
}

impl fmt::Display for ExitCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Success => write!(f, "0 (clean success)"),
            Self::PartialFailure => write!(f, "1 (partial extraction failure)"),
            Self::FatalInitFailure => write!(f, "2 (fatal initialization failure)"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_frd_section_14_table_format() {
        let mut summary = ExtractionSummary::new();
        summary.tables = 42;
        summary.views = 17;
        summary.functions = 3;
        summary.procedures = 8;
        summary.packages = 5;
        summary.indexes = 74;
        summary.triggers = 11;
        summary.synonyms = 9;
        summary.extracted = 169;
        summary.skipped = 12;
        summary.failed = vec![
            ObjectError::new(
                "extract_ddl",
                ObjectType::Table,
                ObjectKey::new("HR", "BAD_TAB"),
                "ORA-00942: table or view does not exist",
            ),
            ObjectError::new(
                "write_file",
                ObjectType::View,
                ObjectKey::new("HR", "BAD_VIEW"),
                "Permission denied",
            ),
        ];

        let formatted = summary.format_table(false);
        let expected = "\
Extraction completed.

Tables:      42
Views:       17
Functions:    3
Procedures:   8
Packages:     5
Indexes:     74
Triggers:    11
Synonyms:     9

Extracted: 169
Skipped:    12
Failed:      2
";
        assert_eq!(formatted, expected);
        assert_eq!(summary.exit_code(), ExitCode::PartialFailure);
        assert_eq!(summary.exit_code().as_i32(), 1);
    }

    #[test]
    fn test_clean_success_exit_code() {
        let mut summary = ExtractionSummary::new();
        summary.record_extracted(ObjectType::Table);
        summary.record_extracted(ObjectType::View);
        assert_eq!(summary.tables, 1);
        assert_eq!(summary.views, 1);
        assert_eq!(summary.extracted, 2);
        assert_eq!(summary.exit_code(), ExitCode::Success);
        assert_eq!(summary.exit_code().as_i32(), 0);
        assert!(summary.exit_code().is_success());
    }

    #[test]
    fn test_fatal_init_exit_code() {
        let code = ExitCode::fatal_init();
        assert_eq!(code, ExitCode::FatalInitFailure);
        assert_eq!(code.as_i32(), 2);
        assert!(code.is_error());
    }

    #[test]
    fn test_object_error_display() {
        let err_no_op = ObjectError::new(
            "extract_ddl",
            ObjectType::Table,
            ObjectKey::new("SCOTT", "EMP"),
            "table not found",
        );
        assert_eq!(
            err_no_op.to_string(),
            "[Table] Failed extract_ddl on SCOTT.EMP: table not found"
        );

        let err_with_op = ObjectError::with_oracle_op(
            "extract_ddl",
            ObjectType::Table,
            ObjectKey::new("SCOTT", "EMP"),
            "DBMS_METADATA.GET_DDL",
            "ORA-31603",
        );
        assert_eq!(
            err_with_op.to_string(),
            "[Table] Failed extract_ddl on SCOTT.EMP (oracle_op: DBMS_METADATA.GET_DDL): ORA-31603"
        );
    }
}
