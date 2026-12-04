//! Oracle DDL extraction via `DBMS_METADATA.GET_DDL` and session transform setup.
//!
//! Ref: SRS.md §10; FRD.md §2 UC-04, §5.
//! Configures deterministic session transforms (`SQLTERMINATOR`, `PRETTY`, suppressing storage clauses).
//! Extracts package specification and package body independently, gracefully catching `ORA-31603`
//! when a package has no body.

use oracledb::Connection;

use super::{is_anyhow_ora_31603, is_ora_31603};
use crate::model::ObjectType;

/// Transform parameters configuration for `DBMS_METADATA.SESSION_TRANSFORM`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransformConfig {
    /// Appends ';' semicolon terminator to extracted SQL statements (default: true).
    pub sql_terminator: bool,
    /// Indents and formats generated SQL statements (default: true).
    pub pretty: bool,
    /// Includes physical segment storage attributes (default: false to produce clean portable DDL).
    pub segment_attributes: bool,
    /// Includes detailed physical storage parameters (default: false).
    pub storage: bool,
    /// Emits separate constraints clauses (default: true).
    pub constraints: bool,
}

impl Default for TransformConfig {
    fn default() -> Self {
        Self {
            sql_terminator: true,
            pretty: true,
            segment_attributes: false,
            storage: false,
            constraints: true,
        }
    }
}

/// Configures Oracle session transforms on `DBMS_METADATA.SESSION_TRANSFORM`.
///
/// Ensures deterministic, pretty-printed, terminated DDL without platform-dependent storage attributes.
pub fn setup_session_transforms(session: &Connection) -> anyhow::Result<()> {
    setup_session_transforms_with(session, TransformConfig::default())
}

/// Configures Oracle session transforms using explicit options.
pub fn setup_session_transforms_with(
    session: &Connection,
    config: TransformConfig,
) -> anyhow::Result<()> {
    let sql_terminator_str = if config.sql_terminator { "TRUE" } else { "FALSE" };
    let pretty_str = if config.pretty { "TRUE" } else { "FALSE" };
    let segment_attr_str = if config.segment_attributes { "TRUE" } else { "FALSE" };
    let storage_str = if config.storage { "TRUE" } else { "FALSE" };
    let constraints_str = if config.constraints { "TRUE" } else { "FALSE" };

    let plsql = format!(
        "BEGIN \
            DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'SQLTERMINATOR', {sql_terminator_str}); \
            DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'PRETTY', {pretty_str}); \
            DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'SEGMENT_ATTRIBUTES', {segment_attr_str}); \
            DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'STORAGE', {storage_str}); \
            DBMS_METADATA.SET_TRANSFORM_PARAM(DBMS_METADATA.SESSION_TRANSFORM, 'CONSTRAINTS', {constraints_str}); \
         END;"
    );

    session
        .execute(&plsql, &[])
        .map_err(|e| anyhow::anyhow!("failed to execute DBMS_METADATA session transform setup: {e}"))?;

    tracing::debug!("DBMS_METADATA session transforms configured successfully.");
    Ok(())
}

/// Extracts raw Oracle DDL for a schema object using `DBMS_METADATA.GET_DDL`.
///
/// Returns `Ok(Some(ddl))` on success, or `Ok(None)` if the object does not exist (`ORA-31603`).
pub fn fetch_object_ddl(
    session: &Connection,
    object_type: ObjectType,
    owner: &str,
    name: &str,
) -> anyhow::Result<Option<String>> {
    let ddl_type = object_type.ddl_type_name();
    execute_get_ddl(session, ddl_type, name, owner)
}

/// Extracts package specification DDL using `DBMS_METADATA.GET_DDL('PACKAGE_SPEC', ...)`.
pub fn fetch_package_spec_ddl(
    session: &Connection,
    owner: &str,
    name: &str,
) -> anyhow::Result<Option<String>> {
    execute_get_ddl(session, "PACKAGE_SPEC", name, owner)
}

/// Extracts package body DDL using `DBMS_METADATA.GET_DDL('PACKAGE_BODY', ...)`.
///
/// **Crucial Requirement**: Gracefully catches `ORA-31603` for packages without bodies
/// and returns `Ok(None)` without error propagation.
pub fn fetch_package_body_ddl(
    session: &Connection,
    owner: &str,
    name: &str,
) -> anyhow::Result<Option<String>> {
    match execute_get_ddl(session, "PACKAGE_BODY", name, owner) {
        Ok(res) => Ok(res),
        Err(e) => {
            if is_anyhow_ora_31603(&e) {
                tracing::debug!(
                    schema = %owner,
                    package = %name,
                    "Package has no package body in Oracle (caught ORA-31603); body DDL omitted"
                );
                Ok(None)
            } else {
                Err(e)
            }
        }
    }
}

/// Extracts dependent DDL (e.g. `CONSTRAINT`, `COMMENT`, `INDEX`) using `DBMS_METADATA.GET_DEPENDENT_DDL`.
///
/// Gracefully returns `Ok(None)` when no dependent objects of the specified type are found (`ORA-31603`).
pub fn fetch_dependent_ddl(
    session: &Connection,
    item_type: &str,
    base_object_name: &str,
    base_object_owner: &str,
) -> anyhow::Result<Option<String>> {
    let query_sql = "SELECT DBMS_METADATA.GET_DEPENDENT_DDL(:item_type, :base_name, :base_owner) FROM DUAL";

    let res = session.query_row_named(
        query_sql,
        &[
            ("item_type", &item_type),
            ("base_name", &base_object_name),
            ("base_owner", &base_object_owner),
        ],
    );

    match res {
        Ok(row) => {
            let ddl_text: Option<String> = row
                .get(0)
                .map_err(|e| anyhow::anyhow!("failed to read dependent DDL CLOB: {e}"))?;
            Ok(ddl_text.map(|t| clean_ddl(&t)))
        }
        Err(e) if *e.kind() == oracledb::ErrorKind::NoDataFound => Ok(None),
        Err(e) => {
            if is_ora_31603(&e) {
                tracing::debug!(
                    item_type = %item_type,
                    base_object = %base_object_name,
                    "No dependent DDL found (ORA-31603)"
                );
                Ok(None)
            } else {
                Err(anyhow::anyhow!("failed to execute GET_DEPENDENT_DDL: {e}"))
            }
        }
    }
}

/// Internal execution helper for `DBMS_METADATA.GET_DDL(:type, :name, :owner)`.
fn execute_get_ddl(
    session: &Connection,
    ddl_type: &str,
    name: &str,
    owner: &str,
) -> anyhow::Result<Option<String>> {
    let name_upper = name.trim().to_ascii_uppercase();
    let owner_upper = owner.trim().to_ascii_uppercase();

    let query_sql = "SELECT DBMS_METADATA.GET_DDL(:obj_type, :name, :owner) FROM DUAL";

    let res = session.query_row_named(
        query_sql,
        &[
            ("obj_type", &ddl_type),
            ("name", &name_upper),
            ("owner", &owner_upper),
        ],
    );

    match res {
        Ok(row) => {
            let ddl_text: Option<String> = row.get(0).map_err(|e| {
                anyhow::anyhow!(
                    "failed to read DDL CLOB for {ddl_type} {owner_upper}.{name_upper}: {e}"
                )
            })?;
            Ok(ddl_text.map(|t| clean_ddl(&t)))
        }
        Err(e) if *e.kind() == oracledb::ErrorKind::NoDataFound => Ok(None),
        Err(e) => {
            if is_ora_31603(&e) {
                tracing::debug!(
                    object_type = %ddl_type,
                    name = %name_upper,
                    owner = %owner_upper,
                    "Object not found in catalog during GET_DDL (ORA-31603)"
                );
                Ok(None)
            } else {
                Err(anyhow::anyhow!(
                    "failed to execute GET_DDL for {ddl_type} {owner_upper}.{name_upper}: {e}"
                ))
            }
        }
    }
}

/// Cleans and normalizes extracted DDL:
/// - Strips Windows CR (`\r`) to guarantee deterministic Unix LF line endings.
/// - Trims excessive trailing whitespace.
fn clean_ddl(raw: &str) -> String {
    let mut normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed_end = normalized.trim_end();
    if trimmed_end.len() < normalized.len() {
        normalized.truncate(trimmed_end.len());
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_ddl_lf_normalization() {
        let input = "CREATE TABLE FOO (\r\n  ID NUMBER\r\n);\r\n\r\n";
        let cleaned = clean_ddl(input);
        assert_eq!(cleaned, "CREATE TABLE FOO (\n  ID NUMBER\n);");
        assert!(!cleaned.contains('\r'));
    }

    #[test]
    fn test_transform_config_defaults() {
        let config = TransformConfig::default();
        assert!(config.sql_terminator);
        assert!(config.pretty);
        assert!(!config.segment_attributes);
        assert!(!config.storage);
        assert!(config.constraints);
    }
}
