use oradoc::accounting::{ExitCode, ExtractionSummary, ObjectError, ObjectKey, ObjectType};

#[test]
fn test_frd_section_14_table_output() {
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

    summary.record_failure(ObjectError::new(
        "extract_ddl",
        ObjectType::Table,
        ObjectKey::new("HR", "BAD_TAB"),
        "ORA-00942: table or view does not exist",
    ));
    summary.record_failure(ObjectError::with_oracle_op(
        "write_file",
        ObjectType::View,
        ObjectKey::new("HR", "BAD_VIEW"),
        "DBMS_METADATA.GET_DDL",
        "Permission denied",
    ));

    assert_eq!(summary.failed_count(), 2);
    assert!(summary.is_partial_failure());
    assert!(!summary.is_clean_success());

    let plain_table = summary.format_table(false);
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
    assert_eq!(plain_table, expected);

    // Verify exit codes according to FRD §13, §14 and SRS §19
    let code = summary.exit_code();
    assert_eq!(code, ExitCode::PartialFailure);
    assert_eq!(code.as_i32(), 1);
    assert!(code.is_error());
}

#[test]
fn test_clean_success_exit_code() {
    let mut summary = ExtractionSummary::new();
    summary.record_discovered(10);
    summary.record_extracted(ObjectType::Table);
    summary.record_extracted(ObjectType::Table);
    summary.record_extracted(ObjectType::View);
    summary.record_skipped_n(7);

    assert_eq!(summary.discovered, 10);
    assert_eq!(summary.extracted, 3);
    assert_eq!(summary.tables, 2);
    assert_eq!(summary.views, 1);
    assert_eq!(summary.skipped, 7);
    assert_eq!(summary.failed_count(), 0);
    assert!(summary.is_clean_success());

    assert_eq!(summary.exit_code(), ExitCode::Success);
    assert_eq!(summary.exit_code().as_i32(), 0);
    assert!(summary.exit_code().is_success());
}

#[test]
fn test_fatal_init_exit_code() {
    let fatal = ExitCode::fatal_init();
    assert_eq!(fatal, ExitCode::FatalInitFailure);
    assert_eq!(fatal.as_i32(), 2);
    assert!(fatal.is_error());
}

#[test]
fn test_object_error_structure_and_display() {
    let err = ObjectError::with_oracle_op(
        "extract_ddl",
        ObjectType::Table,
        ObjectKey::new("SCOTT", "EMP"),
        "DBMS_METADATA.GET_DDL",
        "ORA-31603: object \"EMP\" of type TABLE not found in schema \"SCOTT\"",
    );

    assert_eq!(err.operation, "extract_ddl");
    assert_eq!(err.object_type, ObjectType::Table);
    assert_eq!(err.schema(), "SCOTT");
    assert_eq!(err.object_name(), "EMP");
    assert_eq!(
        err.oracle_operation.as_deref(),
        Some("DBMS_METADATA.GET_DDL")
    );

    let display_str = err.to_string();
    assert!(display_str.contains("[Table]"));
    assert!(display_str.contains("extract_ddl"));
    assert!(display_str.contains("SCOTT.EMP"));
    assert!(display_str.contains("DBMS_METADATA.GET_DDL"));
    assert!(display_str.contains("ORA-31603"));
}
