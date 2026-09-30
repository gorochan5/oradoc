//! Oracle relational table catalog repository querying `ALL_TABLES`, `ALL_TAB_COLUMNS`, and `ALL_TAB_COMMENTS`.
//!
//! Ref: SRS.md §9, §11; FRD.md §3.1, §4.
//! Enforces deterministic ordering on all dictionary queries.
//! Implements bulk queries for schema-wide efficiency.

use std::collections::BTreeMap;
use sibyl::Session;

use super::format_data_type;
use crate::model::{Column, ObjectKey, Table};

/// Fetches all relational tables for a given schema owner from the Oracle catalog.
///
/// Queries `ALL_TABLES`, `ALL_TAB_COMMENTS`, `ALL_TAB_COLUMNS`, and `ALL_COL_COMMENTS` in bulk,
/// strictly enforcing deterministic `ORDER BY` clauses.
pub async fn fetch_tables(
    session: &Session<'_>,
    owner: &str,
    table_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Table>> {
    let owner_upper = owner.trim().to_ascii_uppercase();
    tracing::info!(owner = %owner_upper, "Fetching tables metadata from Oracle catalog...");

    // 1. Fetch table headers & table-level comments
    let mut tables = fetch_table_headers(session, &owner_upper, table_filter).await?;
    if tables.is_empty() {
        return Ok(tables);
    }

    // 2. Fetch table columns and column-level comments in bulk
    fetch_and_attach_columns(session, &owner_upper, &mut tables, table_filter).await?;

    tracing::info!(
        owner = %owner_upper,
        tables_count = tables.len(),
        "Table metadata extraction completed successfully."
    );

    Ok(tables)
}

/// Fetches table headers and table-level comments from `ALL_TABLES` and `ALL_TAB_COMMENTS`.
async fn fetch_table_headers(
    session: &Session<'_>,
    owner: &str,
    table_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Table>> {
    let mut sql = String::from(
        "SELECT \
            t.OWNER, \
            t.TABLE_NAME, \
            t.TABLESPACE_NAME, \
            t.STATUS, \
            c.COMMENTS \
         FROM ALL_TABLES t \
         LEFT JOIN ALL_TAB_COMMENTS c \
            ON t.OWNER = c.OWNER \
           AND t.TABLE_NAME = c.TABLE_NAME \
           AND c.TABLE_TYPE = 'TABLE' \
         WHERE t.OWNER = :owner \
           AND t.TABLE_NAME NOT LIKE 'BIN$%' \
           AND (t.DROPPED = 'NO' OR t.DROPPED IS NULL) "
    );

    if let Some(names) = table_filter
        && !names.is_empty()
    {
        let in_list = names
            .iter()
            .map(|n| format!("'{}'", n.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("  AND t.TABLE_NAME IN ({in_list}) "));
    }

    sql.push_str("ORDER BY t.TABLE_NAME ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_TABLES query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_TABLES query: {e}"))?;

    let mut map = BTreeMap::new();

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch ALL_TABLES row: {e}"))? {
        let tbl_owner: String = row
            .get(0)
            .map_err(|e| anyhow::anyhow!("failed to read OWNER from ALL_TABLES: {e}"))?;
        let tbl_name: String = row
            .get(1)
            .map_err(|e| anyhow::anyhow!("failed to read TABLE_NAME from ALL_TABLES: {e}"))?;
        let tablespace_name: Option<String> = row.get(2).ok();
        let status: Option<String> = row.get(3).ok();
        let comment: Option<String> = row.get(4).ok().flatten();

        let key = ObjectKey::new(tbl_owner, tbl_name);
        let mut table = Table::new(key.clone());
        table.tablespace_name = tablespace_name;
        table.comment = comment;
        if let Some(st) = status {
            table.metadata.insert("STATUS".to_string(), st);
        }

        map.insert(key, table);
    }

    Ok(map)
}

/// Bulk fetches column definitions and comments from `ALL_TAB_COLUMNS` and `ALL_COL_COMMENTS`
/// and attaches them to corresponding `Table` instances.
async fn fetch_and_attach_columns(
    session: &Session<'_>,
    owner: &str,
    tables: &mut BTreeMap<ObjectKey, Table>,
    table_filter: Option<&[&str]>,
) -> anyhow::Result<()> {
    let mut sql = String::from(
        "SELECT \
            c.OWNER, \
            c.TABLE_NAME, \
            c.COLUMN_NAME, \
            c.DATA_TYPE, \
            c.DATA_LENGTH, \
            c.DATA_PRECISION, \
            c.DATA_SCALE, \
            c.NULLABLE, \
            c.COLUMN_ID, \
            c.DATA_DEFAULT, \
            cm.COMMENTS \
         FROM ALL_TAB_COLUMNS c \
         LEFT JOIN ALL_COL_COMMENTS cm \
            ON c.OWNER = cm.OWNER \
           AND c.TABLE_NAME = cm.TABLE_NAME \
           AND c.COLUMN_NAME = cm.COLUMN_NAME \
         WHERE c.OWNER = :owner \
           AND c.TABLE_NAME NOT LIKE 'BIN$%' "
    );

    if let Some(names) = table_filter
        && !names.is_empty()
    {
        let in_list = names
            .iter()
            .map(|n| format!("'{}'", n.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("  AND c.TABLE_NAME IN ({in_list}) "));
    }

    sql.push_str("ORDER BY c.TABLE_NAME ASC, c.COLUMN_ID ASC NULLS LAST, c.COLUMN_NAME ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_TAB_COLUMNS query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_TAB_COLUMNS query: {e}"))?;

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch ALL_TAB_COLUMNS row: {e}"))? {
        let tbl_owner: String = row
            .get(0)
            .map_err(|e| anyhow::anyhow!("failed to read OWNER from ALL_TAB_COLUMNS: {e}"))?;
        let tbl_name: String = row
            .get(1)
            .map_err(|e| anyhow::anyhow!("failed to read TABLE_NAME from ALL_TAB_COLUMNS: {e}"))?;
        let col_name: String = row
            .get(2)
            .map_err(|e| anyhow::anyhow!("failed to read COLUMN_NAME from ALL_TAB_COLUMNS: {e}"))?;
        let data_type: String = row
            .get(3)
            .map_err(|e| anyhow::anyhow!("failed to read DATA_TYPE from ALL_TAB_COLUMNS: {e}"))?;
        let data_length: Option<u32> = row.get(4).ok();
        let data_precision: Option<i32> = row.get(5).ok().flatten();
        let data_scale: Option<i32> = row.get(6).ok().flatten();
        let nullable_str: String = row
            .get(7)
            .unwrap_or_else(|_| "Y".to_string());
        let column_id: u32 = row.get(8).unwrap_or(0);
        let data_default: Option<String> = row.get(9).ok().flatten();
        let col_comment: Option<String> = row.get(10).ok().flatten();

        let table_key = ObjectKey::new(&tbl_owner, &tbl_name);
        if let Some(table) = tables.get_mut(&table_key) {
            let formatted_type = format_data_type(&data_type, data_length, data_precision, data_scale);
            let nullable = nullable_str.trim().eq_ignore_ascii_case("Y");

            let mut col = Column::new(&col_name, formatted_type, nullable, column_id);
            col.data_default = data_default.map(|d| d.trim().to_string());
            col.comment = col_comment;
            col.data_length = data_length;
            col.data_precision = data_precision;
            col.data_scale = data_scale;

            table.add_column(col);
        }
    }

    Ok(())
}
