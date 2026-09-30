//! Oracle table constraint repository querying `ALL_CONSTRAINTS` and `ALL_CONS_COLUMNS`.
//!
//! Ref: SRS.md §9, §11; FRD.md §3.1, §4, §9.
//! Enforces deterministic `ORDER BY` on all dictionary queries.
//! Resolves foreign key parent tables and column mappings in bulk.

use std::collections::BTreeMap;
use sibyl::Session;

use crate::model::table::{Constraint, ConstraintType};
use crate::model::{ObjectKey, Table};

/// Fetches constraints defined on tables owned by `owner`, grouped by table `ObjectKey`.
///
/// Executes bulk queries on `ALL_CONSTRAINTS` and `ALL_CONS_COLUMNS` with deterministic ordering.
pub async fn fetch_constraints(
    session: &Session<'_>,
    owner: &str,
    table_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Vec<Constraint>>> {
    let owner_upper = owner.trim().to_ascii_uppercase();
    tracing::info!(owner = %owner_upper, "Fetching constraints from Oracle catalog...");

    // 1. Fetch constraint definitions
    let mut constraints_map = fetch_constraint_definitions(session, &owner_upper, table_filter).await?;
    if constraints_map.is_empty() {
        return Ok(constraints_map);
    }

    // 2. Fetch constraint column mappings in bulk
    attach_constraint_columns(session, &owner_upper, &mut constraints_map, table_filter).await?;

    // 3. Fetch foreign key referenced parent columns
    attach_foreign_key_referenced_columns(session, &owner_upper, &mut constraints_map).await?;

    tracing::info!(
        owner = %owner_upper,
        tables_with_constraints = constraints_map.len(),
        "Constraints extraction completed successfully."
    );

    Ok(constraints_map)
}

/// Helper to attach fetched constraints directly to their corresponding `Table` instances.
pub fn attach_constraints_to_tables(
    tables: &mut BTreeMap<ObjectKey, Table>,
    constraints_by_table: BTreeMap<ObjectKey, Vec<Constraint>>,
) {
    for (tbl_key, constraints) in constraints_by_table {
        if let Some(table) = tables.get_mut(&tbl_key) {
            for constraint in constraints {
                table.add_constraint(constraint);
            }
        }
    }
}

/// Queries `ALL_CONSTRAINTS` joined with parent constraint metadata for Foreign Keys.
async fn fetch_constraint_definitions(
    session: &Session<'_>,
    owner: &str,
    table_filter: Option<&[&str]>,
) -> anyhow::Result<BTreeMap<ObjectKey, Vec<Constraint>>> {
    let mut sql = String::from(
        "SELECT \
            c.OWNER, \
            c.TABLE_NAME, \
            c.CONSTRAINT_NAME, \
            c.CONSTRAINT_TYPE, \
            c.SEARCH_CONDITION, \
            c.R_OWNER, \
            c.R_CONSTRAINT_NAME, \
            r.TABLE_NAME AS R_TABLE_NAME, \
            c.DELETE_RULE, \
            c.STATUS, \
            c.VALIDATED \
         FROM ALL_CONSTRAINTS c \
         LEFT JOIN ALL_CONSTRAINTS r \
            ON c.R_OWNER = r.OWNER \
           AND c.R_CONSTRAINT_NAME = r.CONSTRAINT_NAME \
         WHERE c.OWNER = :owner \
           AND c.TABLE_NAME NOT LIKE 'BIN$%' \
           AND c.CONSTRAINT_NAME NOT LIKE 'BIN$%' "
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

    sql.push_str("ORDER BY c.TABLE_NAME ASC, c.CONSTRAINT_NAME ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_CONSTRAINTS query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_CONSTRAINTS query: {e}"))?;

    let mut result: BTreeMap<ObjectKey, Vec<Constraint>> = BTreeMap::new();

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch ALL_CONSTRAINTS row: {e}"))? {
        let tbl_owner: String = row
            .get(0)
            .map_err(|e| anyhow::anyhow!("failed to read OWNER from ALL_CONSTRAINTS: {e}"))?;
        let tbl_name: String = row
            .get(1)
            .map_err(|e| anyhow::anyhow!("failed to read TABLE_NAME from ALL_CONSTRAINTS: {e}"))?;
        let cons_name: String = row
            .get(2)
            .map_err(|e| anyhow::anyhow!("failed to read CONSTRAINT_NAME from ALL_CONSTRAINTS: {e}"))?;
        let cons_type_code: String = row
            .get(3)
            .map_err(|e| anyhow::anyhow!("failed to read CONSTRAINT_TYPE from ALL_CONSTRAINTS: {e}"))?;
        let search_condition: Option<String> = row.get(4).ok().flatten();
        let r_owner: Option<String> = row.get(5).ok().flatten();
        let r_constraint_name: Option<String> = row.get(6).ok().flatten();
        let r_table_name: Option<String> = row.get(7).ok().flatten();
        let delete_rule: Option<String> = row.get(8).ok().flatten();
        let status: Option<String> = row.get(9).ok().flatten();
        let validated: Option<String> = row.get(10).ok().flatten();

        let table_key = ObjectKey::new(tbl_owner, tbl_name);
        let cons_type = ConstraintType::from_oracle_code(&cons_type_code, search_condition.as_deref());

        let mut constraint = Constraint::new(cons_name, cons_type);
        constraint.search_condition = search_condition;
        constraint.r_owner = r_owner.clone();
        constraint.r_constraint_name = r_constraint_name;
        if let (Some(ro), Some(rt)) = (r_owner, r_table_name) {
            constraint.r_table_key = Some(ObjectKey::new(ro, rt));
        }
        constraint.delete_rule = delete_rule;
        constraint.status = status;
        constraint.validated = validated;

        result.entry(table_key).or_default().push(constraint);
    }

    Ok(result)
}

/// Bulk queries `ALL_CONS_COLUMNS` and populates the column lists of constraints.
async fn attach_constraint_columns(
    session: &Session<'_>,
    owner: &str,
    constraints_by_table: &mut BTreeMap<ObjectKey, Vec<Constraint>>,
    table_filter: Option<&[&str]>,
) -> anyhow::Result<()> {
    let mut sql = String::from(
        "SELECT \
            OWNER, \
            TABLE_NAME, \
            CONSTRAINT_NAME, \
            COLUMN_NAME, \
            POSITION \
         FROM ALL_CONS_COLUMNS \
         WHERE OWNER = :owner \
           AND TABLE_NAME NOT LIKE 'BIN$%' \
           AND CONSTRAINT_NAME NOT LIKE 'BIN$%' "
    );

    if let Some(names) = table_filter
        && !names.is_empty()
    {
        let in_list = names
            .iter()
            .map(|n| format!("'{}'", n.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>()
            .join(", ");
        sql.push_str(&format!("  AND TABLE_NAME IN ({in_list}) "));
    }

    sql.push_str("ORDER BY TABLE_NAME ASC, CONSTRAINT_NAME ASC, POSITION ASC NULLS LAST, COLUMN_NAME ASC");

    let stmt = session
        .prepare(&sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare ALL_CONS_COLUMNS query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute ALL_CONS_COLUMNS query: {e}"))?;

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch ALL_CONS_COLUMNS row: {e}"))? {
        let tbl_owner: String = row
            .get(0)
            .map_err(|e| anyhow::anyhow!("failed to read OWNER from ALL_CONS_COLUMNS: {e}"))?;
        let tbl_name: String = row
            .get(1)
            .map_err(|e| anyhow::anyhow!("failed to read TABLE_NAME from ALL_CONS_COLUMNS: {e}"))?;
        let cons_name: String = row
            .get(2)
            .map_err(|e| anyhow::anyhow!("failed to read CONSTRAINT_NAME from ALL_CONS_COLUMNS: {e}"))?;
        let col_name: String = row
            .get(3)
            .map_err(|e| anyhow::anyhow!("failed to read COLUMN_NAME from ALL_CONS_COLUMNS: {e}"))?;

        let table_key = ObjectKey::new(tbl_owner, tbl_name);
        if let Some(constraints) = constraints_by_table.get_mut(&table_key)
            && let Some(cons) = constraints.iter_mut().find(|c| c.name == cons_name)
        {
            cons.columns.push(col_name);
        }
    }

    Ok(())
}

/// Bulk queries parent table columns for referential constraints ('R').
async fn attach_foreign_key_referenced_columns(
    session: &Session<'_>,
    owner: &str,
    constraints_by_table: &mut BTreeMap<ObjectKey, Vec<Constraint>>,
) -> anyhow::Result<()> {
    let sql = "SELECT \
            c.OWNER AS FK_OWNER, \
            c.TABLE_NAME AS FK_TABLE, \
            c.CONSTRAINT_NAME AS FK_NAME, \
            col.COLUMN_NAME AS PK_COL \
         FROM ALL_CONSTRAINTS c \
         JOIN ALL_CONSTRAINTS r \
            ON c.R_OWNER = r.OWNER \
           AND c.R_CONSTRAINT_NAME = r.CONSTRAINT_NAME \
         JOIN ALL_CONS_COLUMNS col \
            ON r.OWNER = col.OWNER \
           AND r.CONSTRAINT_NAME = col.CONSTRAINT_NAME \
         WHERE c.OWNER = :owner \
           AND c.CONSTRAINT_TYPE = 'R' \
           AND c.TABLE_NAME NOT LIKE 'BIN$%' \
         ORDER BY c.TABLE_NAME ASC, c.CONSTRAINT_NAME ASC, col.POSITION ASC NULLS LAST, col.COLUMN_NAME ASC";

    let stmt = session
        .prepare(sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare FK referenced columns query: {e}"))?;

    let rows = stmt
        .query(&owner)
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute FK referenced columns query: {e}"))?;

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch FK referenced row: {e}"))? {
        let fk_owner: String = row.get(0)?;
        let fk_table: String = row.get(1)?;
        let fk_name: String = row.get(2)?;
        let pk_col: String = row.get(3)?;

        let table_key = ObjectKey::new(fk_owner, fk_table);
        if let Some(constraints) = constraints_by_table.get_mut(&table_key)
            && let Some(cons) = constraints.iter_mut().find(|c| c.name == fk_name)
        {
            cons.r_columns.push(pk_col);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_attach_constraints_to_tables() {
        let key = ObjectKey::new("HR", "EMPLOYEES");
        let mut tables = BTreeMap::new();
        tables.insert(key.clone(), Table::new(key.clone()));

        let mut constraints = BTreeMap::new();
        let pk = Constraint::primary_key("PK_EMP", vec!["EMPLOYEE_ID".to_string()]);
        constraints.insert(key.clone(), vec![pk]);

        attach_constraints_to_tables(&mut tables, constraints);

        let table = tables.get(&key).unwrap();
        assert_eq!(table.constraints.len(), 1);
        assert_eq!(table.constraints[0].name, "PK_EMP");
        assert_eq!(table.primary_key().unwrap().name, "PK_EMP");
    }
}
