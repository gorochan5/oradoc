//! Oracle view catalog repository querying `ALL_VIEWS`, `ALL_TAB_COLUMNS`, and `ALL_TAB_COMMENTS`.
//!
//! Ref: SRS.md §9, §11; FRD.md §3.2, §4.
//! Enforces deterministic ordering on all dictionary queries.
//! Uses `Table::view` domain representation with column and comment enrichment.

use std::collections::BTreeMap;
use sibyl::Session;

use super::format_data_type;
use crate::model::{Column, ObjectKey, Table};

/// Fetches all views owned by `owner` from `ALL_VIEWS`, `ALL_TAB_COMMENTS`, and `ALL_TAB_COLUMNS`.
///
/// Enforces deterministic `ORDER BY VIEW_NAME ASC`.
pub async fn fetch_views(
    session: &Session<'_>,
    owner: &str,
    view_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Table>> {
    let owner_upper = owner.trim().to_ascii_uppercase();
    tracing::info!(owner = %owner_upper, "Fetching views from Oracle catalog...");

    // 1. Fetch view headers & comments
    let mut views = fetch_view_headers(session, &owner_upper, view_filter).await?;
    if views.is_empty() {
        return Ok(views);
    }

    // 2. Fetch view columns & column comments in bulk
    fetch_and_attach_view_columns(session, &owner_upper, &mut views, view_filter).await?;

    tracing::info!(
        owner = %owner_upper,
        views_count = views.len(),
        "View extraction completed successfully."
    );

    Ok(views)
}

/// Queries `ALL_VIEWS` and `ALL_TAB_COMMENTS` for view definitions.
async fn fetch_view_headers(
    session: &Session<'_>,
    owner: &str,
    view_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Table>> {
    let mut sql = String::from(
        "SELECT \
            v.OWNER, \
            v.VIEW_NAME, \
            v.READ_ONLY, \
            c.COMMENTS \
         FROM ALL_VIEWS v \
         LEFT JOIN ALL_TAB_COMMENTS c \
            ON v.OWNER = c.OWNER \
           AND v.VIEW_NAME = c.TABLE_NAME \
           AND c.TABLE_TYPE = 'VIEW' \
         WHERE v.OWNER = :owner \
           AND v.VIEW_NAME NOT LIKE 'BIN$%' "
    );

    if let Some(names) = view_filter
        && !names.is_empty()
    {
        let in_list = names
            .iter()
            .map(|n| format!("'{}'", n.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("  AND v.VIEW_NAME IN ({in_list}) "));
    }

    sql.push_str("ORDER BY v.VIEW_NAME ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_VIEWS query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_VIEWS query: {e}"))?;

    let mut map = BTreeMap::new();

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch ALL_VIEWS row: {e}"))? {
        let view_owner: String = row
            .get(0)
            .map_err(|e| anyhow::anyhow!("failed to read OWNER from ALL_VIEWS: {e}"))?;
        let view_name: String = row
            .get(1)
            .map_err(|e| anyhow::anyhow!("failed to read VIEW_NAME from ALL_VIEWS: {e}"))?;
        let read_only: Option<String> = row.get(2).ok().flatten();
        let comment: Option<String> = row.get(3).ok().flatten();

        let key = ObjectKey::new(view_owner, view_name);
        let mut view = Table::view(key.clone());
        view.comment = comment;

        if let Some(ro) = read_only {
            view.metadata.insert("READ_ONLY".to_string(), ro);
        }

        map.insert(key, view);
    }

    Ok(map)
}

/// Bulk queries columns of views from `ALL_TAB_COLUMNS` and attaches them to corresponding `Table` instances.
async fn fetch_and_attach_view_columns(
    session: &Session<'_>,
    owner: &str,
    views: &mut BTreeMap<ObjectKey, Table>,
    view_filter: Option<&[&str]>,
) -> anyhow::Result<()> {
    let mut sql = String::from(
        "SELECT \
            c.OWNER, \
            c.TABLE_NAME AS VIEW_NAME, \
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
         JOIN ALL_VIEWS v \
            ON c.OWNER = v.OWNER \
           AND c.TABLE_NAME = v.VIEW_NAME \
         LEFT JOIN ALL_COL_COMMENTS cm \
            ON c.OWNER = cm.OWNER \
           AND c.TABLE_NAME = cm.TABLE_NAME \
           AND c.COLUMN_NAME = cm.COLUMN_NAME \
         WHERE c.OWNER = :owner \
           AND c.TABLE_NAME NOT LIKE 'BIN$%' "
    );

    if let Some(names) = view_filter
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
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_TAB_COLUMNS for views query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_TAB_COLUMNS for views query: {e}"))?;

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch view column row: {e}"))? {
        let v_owner: String = row.get(0)?;
        let v_name: String = row.get(1)?;
        let col_name: String = row.get(2)?;
        let data_type: String = row.get(3)?;
        let data_length: Option<u32> = row.get(4).ok();
        let data_precision: Option<i32> = row.get(5).ok().flatten();
        let data_scale: Option<i32> = row.get(6).ok().flatten();
        let nullable_str: String = row.get(7).unwrap_or_else(|_| "Y".to_string());
        let column_id: u32 = row.get(8).unwrap_or(0);
        let data_default: Option<String> = row.get(9).ok().flatten();
        let col_comment: Option<String> = row.get(10).ok().flatten();

        let key = ObjectKey::new(v_owner, v_name);
        if let Some(view) = views.get_mut(&key) {
            let formatted_type = format_data_type(&data_type, data_length, data_precision, data_scale);
            let nullable = nullable_str.trim().eq_ignore_ascii_case("Y");

            let mut col = Column::new(&col_name, formatted_type, nullable, column_id);
            col.data_default = data_default.map(|d| d.trim().to_string());
            col.comment = col_comment;
            col.data_length = data_length;
            col.data_precision = data_precision;
            col.data_scale = data_scale;

            view.add_column(col);
        }
    }

    Ok(())
}
