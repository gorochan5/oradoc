//! Oracle synonym catalog repository querying `ALL_SYNONYMS`.
//!
//! Ref: SRS.md §9, §11; FRD.md §3.8, §4.
//! Enforces deterministic ordering on all dictionary queries.
//! Resolves target object identities, database links, and public/private scope.

use std::collections::BTreeMap;
use sibyl::Session;

use crate::model::synonym::Synonym;
use crate::model::ObjectKey;

/// Fetches synonyms defined for a schema owner (and optionally PUBLIC synonyms pointing to owner's objects).
///
/// Enforces deterministic `ORDER BY OWNER ASC, SYNONYM_NAME ASC`.
pub async fn fetch_synonyms(
    session: &Session<'_>,
    owner: &str,
    include_public: bool,
    synonym_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Synonym>> {
    let owner_upper = owner.trim().to_ascii_uppercase();
    tracing::info!(owner = %owner_upper, include_public, "Fetching synonyms from Oracle catalog...");

    let mut sql = if include_public {
        String::from(
            "SELECT \
                OWNER, \
                SYNONYM_NAME, \
                TABLE_OWNER, \
                TABLE_NAME, \
                DB_LINK \
             FROM ALL_SYNONYMS \
             WHERE (OWNER = :owner OR (OWNER = 'PUBLIC' AND TABLE_OWNER = :owner)) \
               AND SYNONYM_NAME NOT LIKE 'BIN$%' "
        )
    } else {
        String::from(
            "SELECT \
                OWNER, \
                SYNONYM_NAME, \
                TABLE_OWNER, \
                TABLE_NAME, \
                DB_LINK \
             FROM ALL_SYNONYMS \
             WHERE OWNER = :owner \
               AND SYNONYM_NAME NOT LIKE 'BIN$%' "
        )
    };

    if let Some(names) = synonym_filter
        && !names.is_empty()
    {
        let in_list = names
            .iter()
            .map(|n| format!("'{}'", n.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("  AND SYNONYM_NAME IN ({in_list}) "));
    }

    sql.push_str("ORDER BY OWNER ASC, SYNONYM_NAME ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_SYNONYMS query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_SYNONYMS query: {e}"))?;

    let mut synonyms = BTreeMap::new();

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch ALL_SYNONYMS row: {e}"))? {
        let syn_owner: String = row
            .get(0)
            .map_err(|e| anyhow::anyhow!("failed to read OWNER from ALL_SYNONYMS: {e}"))?;
        let syn_name: String = row
            .get(1)
            .map_err(|e| anyhow::anyhow!("failed to read SYNONYM_NAME from ALL_SYNONYMS: {e}"))?;
        let tbl_owner: String = row
            .get(2)
            .unwrap_or_else(|_| owner_upper.clone());
        let tbl_name: String = row
            .get(3)
            .map_err(|e| anyhow::anyhow!("failed to read TABLE_NAME from ALL_SYNONYMS: {e}"))?;
        let db_link: Option<String> = row.get(4).ok().flatten();

        let key = ObjectKey::new(syn_owner, syn_name);
        let target = ObjectKey::new(tbl_owner, tbl_name);
        let mut synonym = Synonym::new(key.clone(), target);
        synonym.db_link = db_link;

        synonyms.insert(key, synonym);
    }

    tracing::info!(
        owner = %owner_upper,
        synonyms_count = synonyms.len(),
        "Synonym extraction completed successfully."
    );

    Ok(synonyms)
}
