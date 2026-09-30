//! Oracle dependency catalog repository querying `ALL_DEPENDENCIES`.
//!
//! Ref: SRS.md §9, §11, §12; FRD.md §2 UC-06, §4.
//! Enforces deterministic ordering on all dictionary queries.
//! Resolves structural dependency links across tables, views, PL/SQL routines, packages, and triggers.

use std::collections::{BTreeMap, BTreeSet};
use sibyl::Session;

use crate::model::package::Package;
use crate::model::routine::Routine;
use crate::model::trigger::Trigger;
use crate::model::{ObjectKey, Table};

/// Fetches object dependencies for a given owner from `ALL_DEPENDENCIES`.
///
/// Returns a deterministic mapping from dependent object `ObjectKey` to the set of
/// referenced `ObjectKey`s.
///
/// Enforces deterministic `ORDER BY NAME ASC, TYPE ASC, REFERENCED_OWNER ASC, REFERENCED_NAME ASC, REFERENCED_TYPE ASC`.
pub async fn fetch_dependencies(
    session: &Session<'_>,
    owner: &str,
    name_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, BTreeSet<ObjectKey>>> {
    let owner_upper = owner.trim().to_ascii_uppercase();
    tracing::info!(owner = %owner_upper, "Fetching object dependencies from Oracle catalog...");

    let mut sql = String::from(
        "SELECT \
            OWNER, \
            NAME, \
            TYPE, \
            REFERENCED_OWNER, \
            REFERENCED_NAME, \
            REFERENCED_TYPE \
         FROM ALL_DEPENDENCIES \
         WHERE OWNER = :owner \
           AND NAME NOT LIKE 'BIN$%' \
           AND REFERENCED_NAME NOT LIKE 'BIN$%' "
    );

    if let Some(names) = name_filter
        && !names.is_empty()
    {
        let in_list = names
            .iter()
            .map(|n| format!("'{}'", n.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("  AND NAME IN ({in_list}) "));
    }

    sql.push_str("ORDER BY NAME ASC, TYPE ASC, REFERENCED_OWNER ASC, REFERENCED_NAME ASC, REFERENCED_TYPE ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_DEPENDENCIES query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_DEPENDENCIES query: {e}"))?;

    let mut dependencies: BTreeMap<ObjectKey, BTreeSet<ObjectKey>> = BTreeMap::new();

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch dependency row: {e}"))? {
        let src_owner: String = row.get(0)?;
        let src_name: String = row.get(1)?;
        let _src_type: String = row.get(2)?;
        let ref_owner: Option<String> = row.get(3).ok().flatten();
        let ref_name: String = row.get(4)?;
        let _ref_type: Option<String> = row.get(5).ok().flatten();

        let source_key = ObjectKey::new(src_owner, src_name);
        let target_owner = ref_owner.unwrap_or_else(|| owner_upper.clone());
        let target_key = ObjectKey::new(target_owner, ref_name);

        dependencies.entry(source_key).or_default().insert(target_key);
    }

    tracing::info!(
        owner = %owner_upper,
        sources_count = dependencies.len(),
        "Dependency extraction completed successfully."
    );

    Ok(dependencies)
}

/// Attaches extracted dependencies to tables, views, routines, packages, and triggers,
/// and populates reverse `referenced_by` links on target tables and views.
pub fn attach_dependencies_to_all(
    tables: &mut BTreeMap<ObjectKey, Table>,
    views: &mut BTreeMap<ObjectKey, Table>,
    routines: &mut BTreeMap<ObjectKey, Routine>,
    packages: &mut BTreeMap<ObjectKey, Package>,
    triggers: &mut BTreeMap<ObjectKey, Trigger>,
    dependencies: &BTreeMap<ObjectKey, BTreeSet<ObjectKey>>,
) {
    for (source_key, targets) in dependencies {
        for target_key in targets {
            // Forward dependency enrichment
            if let Some(tbl) = tables.get_mut(source_key) {
                tbl.dependencies.insert(target_key.clone());
            } else if let Some(v) = views.get_mut(source_key) {
                v.dependencies.insert(target_key.clone());
            } else if let Some(r) = routines.get_mut(source_key) {
                r.add_dependency(target_key.clone());
            } else if let Some(p) = packages.get_mut(source_key) {
                p.add_dependency(target_key.clone());
            } else if let Some(trg) = triggers.get_mut(source_key) {
                trg.add_dependency(target_key.clone());
            }

            // Reverse reference enrichment on target tables/views
            if let Some(target_tbl) = tables.get_mut(target_key) {
                target_tbl.referenced_by.insert(source_key.clone());
            } else if let Some(target_view) = views.get_mut(target_key) {
                target_view.referenced_by.insert(source_key.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_attach_dependencies_to_all() {
        let tbl_key = ObjectKey::new("HR", "EMPLOYEES");
        let view_key = ObjectKey::new("HR", "EMP_DETAILS_VIEW");

        let mut tables = BTreeMap::new();
        tables.insert(tbl_key.clone(), Table::new(tbl_key.clone()));

        let mut views = BTreeMap::new();
        views.insert(view_key.clone(), Table::view(view_key.clone()));

        let mut routines = BTreeMap::new();
        let mut packages = BTreeMap::new();
        let mut triggers = BTreeMap::new();

        let mut deps = BTreeMap::new();
        let mut targets = BTreeSet::new();
        targets.insert(tbl_key.clone());
        deps.insert(view_key.clone(), targets);

        attach_dependencies_to_all(
            &mut tables,
            &mut views,
            &mut routines,
            &mut packages,
            &mut triggers,
            &deps,
        );

        // View depends on Table
        assert!(views.get(&view_key).unwrap().dependencies.contains(&tbl_key));
        // Table is referenced by View
        assert!(tables.get(&tbl_key).unwrap().referenced_by.contains(&view_key));
    }
}
