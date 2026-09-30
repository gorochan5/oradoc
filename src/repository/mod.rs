//! Catalog extraction repositories and Oracle data dictionary query modules.
//!
//! Provides deterministic metadata and DDL extraction conforming to:
//! - SRS.md §9 (Oracle Metadata Sources)
//! - SRS.md §10 (DDL Requirements)
//! - FRD.md §4 (Metadata Query Requirements)
//! - FRD.md §5 (DDL Mapping)
//!
//! All queries enforce deterministic `ORDER BY` clauses to ensure reproducible output.
//! Bulk queries are prioritized for efficient schema-level extraction.

#![forbid(unsafe_code)]

pub mod constraints;
pub mod ddl;
pub mod dependencies;
pub mod discovery;
pub mod indexes;
pub mod plsql;
pub mod synonyms;
pub mod tables;
pub mod triggers;
pub mod views;

// Convenient re-exports of primary repository operations
pub use constraints::{attach_constraints_to_tables, fetch_constraints};
pub use ddl::{fetch_object_ddl, fetch_package_body_ddl, fetch_package_spec_ddl, setup_session_transforms};
pub use dependencies::{attach_dependencies_to_all, fetch_dependencies};
pub use discovery::{discover_objects, filter_discovery, DiscoveredObject, ExtractionJob};
pub use indexes::fetch_indexes;
pub use plsql::{fetch_packages, fetch_routines, fetch_source};
pub use synonyms::fetch_synonyms;
pub use tables::fetch_tables;
pub use triggers::fetch_triggers;
pub use views::fetch_views;

/// Reads an asynchronous Oracle CLOB into a standard Rust `String`.
///
/// Handles zero-length and multi-character LOB buffers safely.
pub async fn read_clob(clob: &sibyl::CLOB<'_>) -> Result<String, sibyl::Error> {
    let len = clob.len().await?;
    if len == 0 {
        return Ok(String::new());
    }
    let mut buffer = String::with_capacity(len);
    clob.read(0, len, &mut buffer).await?;
    Ok(buffer)
}

/// Checks whether a [`sibyl::Error`] represents Oracle error `ORA-31603`
/// ("object of type ... not found in schema ...").
#[must_use]
pub fn is_ora_31603(err: &sibyl::Error) -> bool {
    match err {
        sibyl::Error::Oracle(code, msg) => *code == 31603 || msg.contains("31603") || msg.contains("ORA-31603"),
        sibyl::Error::Interface(msg) => msg.contains("31603") || msg.contains("ORA-31603"),
        _ => false,
    }
}

/// Checks whether an [`anyhow::Error`] represents Oracle error `ORA-31603`.
#[must_use]
pub fn is_anyhow_ora_31603(err: &anyhow::Error) -> bool {
    if let Some(sibyl_err) = err.downcast_ref::<sibyl::Error>() {
        return is_ora_31603(sibyl_err);
    }
    let msg = err.to_string();
    msg.contains("31603") || msg.contains("ORA-31603")
}

/// Formats an Oracle column data type with appropriate precision, scale, or length specifiers.
///
/// Examples:
/// - `VARCHAR2`, length 50 -> `VARCHAR2(50)`
/// - `NUMBER`, precision 10, scale 2 -> `NUMBER(10,2)`
/// - `NUMBER`, precision 10, scale 0 -> `NUMBER(10)`
/// - `NUMBER`, None, None -> `NUMBER`
/// - `DATE` -> `DATE`
#[must_use]
pub fn format_data_type(
    data_type: &str,
    data_length: Option<u32>,
    data_precision: Option<i32>,
    data_scale: Option<i32>,
) -> String {
    let upper = data_type.trim().to_ascii_uppercase();

    match upper.as_str() {
        "VARCHAR2" | "CHAR" | "NVARCHAR2" | "NCHAR" | "RAW" => {
            if let Some(len) = data_length {
                format!("{upper}({len})")
            } else {
                upper
            }
        }
        "NUMBER" => {
            match (data_precision, data_scale) {
                (Some(p), Some(s)) if s > 0 => format!("{upper}({p},{s})"),
                (Some(p), Some(0)) => format!("{upper}({p})"),
                (Some(p), None) => format!("{upper}({p})"),
                _ => upper,
            }
        }
        "FLOAT" => {
            if let Some(p) = data_precision {
                format!("{upper}({p})")
            } else {
                upper
            }
        }
        _ => upper,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_data_type() {
        assert_eq!(
            format_data_type("VARCHAR2", Some(50), None, None),
            "VARCHAR2(50)"
        );
        assert_eq!(
            format_data_type("CHAR", Some(1), None, None),
            "CHAR(1)"
        );
        assert_eq!(
            format_data_type("NUMBER", Some(22), Some(10), Some(2)),
            "NUMBER(10,2)"
        );
        assert_eq!(
            format_data_type("NUMBER", Some(22), Some(5), Some(0)),
            "NUMBER(5)"
        );
        assert_eq!(
            format_data_type("NUMBER", Some(22), None, None),
            "NUMBER"
        );
        assert_eq!(
            format_data_type("DATE", Some(7), None, None),
            "DATE"
        );
        assert_eq!(
            format_data_type("CLOB", None, None, None),
            "CLOB"
        );
        assert_eq!(
            format_data_type("TIMESTAMP(6)", None, None, None),
            "TIMESTAMP(6)"
        );
    }

    #[test]
    fn test_is_ora_31603() {
        let err1 = sibyl::Error::Oracle(31603, "ORA-31603: object not found".to_string());
        assert!(is_ora_31603(&err1));

        let err2 = sibyl::Error::Oracle(942, "ORA-00942: table or view does not exist".to_string());
        assert!(!is_ora_31603(&err2));

        let anyhow_err = anyhow::anyhow!("Failed: ORA-31603: object FOO not found");
        assert!(is_anyhow_ora_31603(&anyhow_err));
    }
}
