//! Oracle database trigger catalog repository querying `ALL_TRIGGERS`.
//!
//! Ref: SRS.md §9, §11; FRD.md §3.7, §4.
//! Enforces deterministic ordering on all dictionary queries.
//! Resolves base object association, triggering events, and trigger timing.

use std::collections::BTreeMap;
use sibyl::Session;

use crate::model::trigger::Trigger;
use crate::model::ObjectKey;

/// Fetches database triggers owned by `owner` from `ALL_TRIGGERS`.
///
/// Enforces deterministic `ORDER BY TRIGGER_NAME ASC`.
pub async fn fetch_triggers(
    session: &Session<'_>,
    owner: &str,
    trigger_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Trigger>> {
    let owner_upper = owner.trim().to_ascii_uppercase();
    tracing::info!(owner = %owner_upper, "Fetching triggers from Oracle catalog...");

    let mut sql = String::from(
        "SELECT \
            OWNER, \
            TRIGGER_NAME, \
            TRIGGER_TYPE, \
            TRIGGERING_EVENT, \
            TABLE_OWNER, \
            TABLE_NAME, \
            BASE_OBJECT_TYPE, \
            STATUS, \
            ACTION_TYPE, \
            DESCRIPTION \
         FROM ALL_TRIGGERS \
         WHERE OWNER = :owner \
           AND TRIGGER_NAME NOT LIKE 'BIN$%' "
    );

    if let Some(names) = trigger_filter
        && !names.is_empty()
    {
        let in_list = names
            .iter()
            .map(|n| format!("'{}'", n.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("  AND TRIGGER_NAME IN ({in_list}) "));
    }

    sql.push_str("ORDER BY TRIGGER_NAME ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_TRIGGERS query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_TRIGGERS query: {e}"))?;

    let mut triggers = BTreeMap::new();

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch ALL_TRIGGERS row: {e}"))? {
        let trg_owner: String = row
            .get(0)
            .map_err(|e| anyhow::anyhow!("failed to read OWNER from ALL_TRIGGERS: {e}"))?;
        let trg_name: String = row
            .get(1)
            .map_err(|e| anyhow::anyhow!("failed to read TRIGGER_NAME from ALL_TRIGGERS: {e}"))?;
        let trg_type: String = row
            .get(2)
            .map_err(|e| anyhow::anyhow!("failed to read TRIGGER_TYPE from ALL_TRIGGERS: {e}"))?;
        let event: String = row
            .get(3)
            .map_err(|e| anyhow::anyhow!("failed to read TRIGGERING_EVENT from ALL_TRIGGERS: {e}"))?;
        let tbl_owner: Option<String> = row.get(4).ok().flatten();
        let tbl_name: Option<String> = row.get(5).ok().flatten();
        let base_obj_type: Option<String> = row.get(6).ok().flatten();
        let status: Option<String> = row.get(7).ok().flatten();
        let action_type: Option<String> = row.get(8).ok().flatten();
        let _description: Option<String> = row.get(9).ok().flatten();

        let key = ObjectKey::new(&trg_owner, &trg_name);
        let base_object = match (tbl_owner, tbl_name) {
            (Some(o), Some(t)) if !o.is_empty() && !t.is_empty() => Some(ObjectKey::new(o, t)),
            _ => None,
        };

        let mut trigger = Trigger::new(key.clone(), base_object, &trg_type, &event);
        trigger.status = status;

        // Determine timing category from trigger_type
        let type_upper = trg_type.to_ascii_uppercase();
        if type_upper.starts_with("BEFORE") {
            trigger.timing = Some("BEFORE".to_string());
        } else if type_upper.starts_with("AFTER") {
            trigger.timing = Some("AFTER".to_string());
        } else if type_upper.starts_with("INSTEAD OF") {
            trigger.timing = Some("INSTEAD OF".to_string());
        }

        if let Some(bot) = base_obj_type {
            trigger.metadata.insert("BASE_OBJECT_TYPE".to_string(), bot);
        }
        if let Some(at) = action_type {
            trigger.metadata.insert("ACTION_TYPE".to_string(), at);
        }

        triggers.insert(key, trigger);
    }

    tracing::info!(
        owner = %owner_upper,
        triggers_count = triggers.len(),
        "Trigger extraction completed successfully."
    );

    Ok(triggers)
}
