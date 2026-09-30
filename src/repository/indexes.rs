//! Oracle index catalog repository querying `ALL_INDEXES`, `ALL_IND_COLUMNS`, and `ALL_IND_EXPRESSIONS`.
//!
//! Ref: SRS.md §9, §11; FRD.md §3.6, §4.
//! Enforces deterministic ordering on all dictionary queries.
//! Collects column positions, sort order (ASC/DESC), and function-based expressions.

use std::collections::BTreeMap;
use sibyl::Session;

use crate::model::index::{Index, IndexColumn};
use crate::model::ObjectKey;

/// Fetches all indexes owned by `owner` in bulk from the Oracle catalog.
///
/// Queries `ALL_INDEXES`, `ALL_IND_COLUMNS`, and `ALL_IND_EXPRESSIONS` with deterministic `ORDER BY`.
pub async fn fetch_indexes(
    session: &Session<'_>,
    owner: &str,
    index_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Index>> {
    let owner_upper = owner.trim().to_ascii_uppercase();
    tracing::info!(owner = %owner_upper, "Fetching indexes from Oracle catalog...");

    // 1. Fetch index headers
    let mut indexes = fetch_index_headers(session, &owner_upper, index_filter).await?;
    if indexes.is_empty() {
        return Ok(indexes);
    }

    // 2. Fetch index columns in bulk
    attach_index_columns(session, &owner_upper, &mut indexes, index_filter).await?;

    // 3. Fetch function-based expressions if any
    attach_index_expressions(session, &owner_upper, &mut indexes).await?;

    tracing::info!(
        owner = %owner_upper,
        indexes_count = indexes.len(),
        "Index extraction completed successfully."
    );

    Ok(indexes)
}

/// Queries `ALL_INDEXES` with deterministic ordering.
async fn fetch_index_headers(
    session: &Session<'_>,
    owner: &str,
    index_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Index>> {
    let mut sql = String::from(
        "SELECT \
            OWNER, \
            INDEX_NAME, \
            TABLE_OWNER, \
            TABLE_NAME, \
            INDEX_TYPE, \
            UNIQUENESS, \
            TABLESPACE_NAME, \
            STATUS \
         FROM ALL_INDEXES \
         WHERE OWNER = :owner \
           AND INDEX_NAME NOT LIKE 'BIN$%' \
           AND TABLE_NAME NOT LIKE 'BIN$%' "
    );

    if let Some(names) = index_filter
        && !names.is_empty()
    {
        let in_list = names
            .iter()
            .map(|n| format!("'{}'", n.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("  AND INDEX_NAME IN ({in_list}) "));
    }

    sql.push_str("ORDER BY INDEX_NAME ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_INDEXES query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_INDEXES query: {e}"))?;

    let mut map = BTreeMap::new();

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch ALL_INDEXES row: {e}"))? {
        let idx_owner: String = row
            .get(0)
            .map_err(|e| anyhow::anyhow!("failed to read OWNER from ALL_INDEXES: {e}"))?;
        let idx_name: String = row
            .get(1)
            .map_err(|e| anyhow::anyhow!("failed to read INDEX_NAME from ALL_INDEXES: {e}"))?;
        let tbl_owner: String = row
            .get(2)
            .map_err(|e| anyhow::anyhow!("failed to read TABLE_OWNER from ALL_INDEXES: {e}"))?;
        let tbl_name: String = row
            .get(3)
            .map_err(|e| anyhow::anyhow!("failed to read TABLE_NAME from ALL_INDEXES: {e}"))?;
        let idx_type: String = row
            .get(4)
            .map_err(|e| anyhow::anyhow!("failed to read INDEX_TYPE from ALL_INDEXES: {e}"))?;
        let uniqueness: String = row
            .get(5)
            .unwrap_or_else(|_| "NONUNIQUE".to_string());
        let tablespace_name: Option<String> = row.get(6).ok().flatten();
        let status: Option<String> = row.get(7).ok().flatten();

        let key = ObjectKey::new(idx_owner, idx_name);
        let table_key = ObjectKey::new(tbl_owner, tbl_name);
        let is_unique = uniqueness.trim().eq_ignore_ascii_case("UNIQUE");

        let mut index = Index::new(key.clone(), table_key, idx_type, is_unique);
        index.tablespace_name = tablespace_name;
        index.status = status;

        map.insert(key, index);
    }

    Ok(map)
}

/// Bulk queries `ALL_IND_COLUMNS` and populates the column list for each index.
async fn attach_index_columns(
    session: &Session<'_>,
    owner: &str,
    indexes: &mut BTreeMap<ObjectKey, Index>,
    index_filter: Option<&[&str]>,
) -> anyhow::Result<()> {
    let mut sql = String::from(
        "SELECT \
            INDEX_OWNER, \
            INDEX_NAME, \
            COLUMN_NAME, \
            COLUMN_POSITION, \
            DESCEND \
         FROM ALL_IND_COLUMNS \
         WHERE INDEX_OWNER = :owner \
           AND INDEX_NAME NOT LIKE 'BIN$%' "
    );

    if let Some(names) = index_filter
        && !names.is_empty()
    {
        let in_list = names
            .iter()
            .map(|n| format!("'{}'", n.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("  AND INDEX_NAME IN ({in_list}) "));
    }

    sql.push_str("ORDER BY INDEX_NAME ASC, COLUMN_POSITION ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_IND_COLUMNS query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_IND_COLUMNS query: {e}"))?;

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch ALL_IND_COLUMNS row: {e}"))? {
        let idx_owner: String = row.get(0)?;
        let idx_name: String = row.get(1)?;
        let col_name: String = row.get(2)?;
        let col_pos: u32 = row.get(3)?;
        let descend: String = row.get(4).unwrap_or_else(|_| "ASC".to_string());

        let key = ObjectKey::new(idx_owner, idx_name);
        if let Some(index) = indexes.get_mut(&key) {
            index.columns.push(IndexColumn::new(col_name, col_pos, descend));
        }
    }

    Ok(())
}

/// Bulk queries `ALL_IND_EXPRESSIONS` to enrich function-based index columns.
async fn attach_index_expressions(
    session: &Session<'_>,
    owner: &str,
    indexes: &mut BTreeMap<ObjectKey, Index>,
) -> anyhow::Result<()> {
    let sql = "SELECT \
            INDEX_OWNER, \
            INDEX_NAME, \
            COLUMN_EXPRESSION, \
            COLUMN_POSITION \
         FROM ALL_IND_EXPRESSIONS \
         WHERE INDEX_OWNER = :owner \
           AND INDEX_NAME NOT LIKE 'BIN$%' \
         ORDER BY INDEX_NAME ASC, COLUMN_POSITION ASC";

    let stmt = match session.prepare(sql).await {
        Ok(s) => s,
        Err(e) => {
            tracing::debug!("ALL_IND_EXPRESSIONS query skipped or unavailable: {e}");
            return Ok(());
        }
    };

    let rows = match stmt.query(&owner).await {
        Ok(r) => r,
        Err(e) => {
            tracing::debug!("ALL_IND_EXPRESSIONS query execution skipped: {e}");
            return Ok(());
        }
    };

    while let Ok(Some(row)) = rows.next().await {
        let idx_owner: String = match row.get(0) {
            Ok(o) => o,
            Err(_) => continue,
        };
        let idx_name: String = match row.get(1) {
            Ok(n) => n,
            Err(_) => continue,
        };
        let expr: Option<String> = row.get(2).ok().flatten();
        let col_pos: u32 = match row.get(3) {
            Ok(p) => p,
            Err(_) => continue,
        };

        let key = ObjectKey::new(idx_owner, idx_name);
        if let Some(index) = indexes.get_mut(&key)
            && let Some(col) = index.columns.iter_mut().find(|c| c.position == col_pos)
        {
            col.expression = expr;
        }
    }

    Ok(())
}
