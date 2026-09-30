//! Oracle schema object discovery querying `ALL_OBJECTS`.
//!
//! Ref: SRS.md §5, §8, §9, §17; FRD.md §2 UC-03, §6.
//! Queries `ALL_OBJECTS` with deterministic `ORDER BY OBJECT_TYPE ASC, OBJECT_NAME ASC`.

use std::fmt;
use serde::{Deserialize, Serialize};
use sibyl::Session;

use crate::config::{ExtractionConfig, FilterConfig};
use crate::model::{ObjectKey, ObjectType};

/// Represents an Oracle schema object discovered in the data dictionary.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct DiscoveredObject {
    /// Canonical identity of the object (owner and name).
    pub key: ObjectKey,
    /// Object family category.
    pub object_type: ObjectType,
    /// Compilation or validation status (e.g. "VALID", "INVALID", "N/A").
    pub status: String,
}

impl DiscoveredObject {
    /// Creates a new `DiscoveredObject`.
    #[must_use]
    pub fn new(key: ObjectKey, object_type: ObjectType, status: impl Into<String>) -> Self {
        Self {
            key,
            object_type,
            status: status.into(),
        }
    }

    /// Canonical identifier string formatted as `OWNER.NAME`.
    #[must_use]
    pub fn canonical_name(&self) -> String {
        format!("{}.{}", self.key.owner, self.key.name)
    }
}

impl fmt::Display for DiscoveredObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {}.{} [{}]",
            self.object_type, self.key.owner, self.key.name, self.status
        )
    }
}

/// An extraction unit of work produced from discovery and filtering.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ExtractionJob {
    /// The target object to extract.
    pub object: DiscoveredObject,
}

impl ExtractionJob {
    /// Wraps a discovered object into an extraction job.
    #[must_use]
    pub fn new(object: DiscoveredObject) -> Self {
        Self { object }
    }
}

/// Discovers database objects from Oracle `ALL_OBJECTS` for a given schema owner and configuration.
///
/// Strictly enforces deterministic ordering:
/// `ORDER BY OBJECT_TYPE ASC, OBJECT_NAME ASC`.
pub async fn discover_objects(
    session: &Session<'_>,
    owner: &str,
    config: &ExtractionConfig,
) -> anyhow::Result<Vec<DiscoveredObject>> {
    let owner_upper = owner.trim().to_ascii_uppercase();
    tracing::info!(owner = %owner_upper, "Discovering schema objects from ALL_OBJECTS...");

    // Build the list of active Oracle object types to query based on configuration
    let mut type_literals = Vec::new();
    if config.get_tables {
        type_literals.push("'TABLE'");
    }
    if config.get_views {
        type_literals.push("'VIEW'");
    }
    if config.get_functions {
        type_literals.push("'FUNCTION'");
    }
    if config.get_procedures {
        type_literals.push("'PROCEDURE'");
    }
    if config.get_packages {
        type_literals.push("'PACKAGE'");
    }
    if config.get_indexes {
        type_literals.push("'INDEX'");
    }
    if config.get_triggers {
        type_literals.push("'TRIGGER'");
    }
    if config.get_synonyms {
        type_literals.push("'SYNONYM'");
    }

    if type_literals.is_empty() {
        tracing::warn!("No object families are enabled in configuration; discovery returning empty list.");
        return Ok(Vec::new());
    }

    let in_clause = type_literals.join(", ");
    let query_sql = format!(
        "SELECT OWNER, OBJECT_NAME, OBJECT_TYPE, STATUS \
         FROM ALL_OBJECTS \
         WHERE OWNER = :owner \
           AND OBJECT_TYPE IN ({in_clause}) \
           AND OBJECT_NAME NOT LIKE 'BIN$%' \
           AND (GENERATED = 'N' OR GENERATED IS NULL) \
           AND (SECONDARY = 'N' OR SECONDARY IS NULL) \
         ORDER BY OBJECT_TYPE ASC, OBJECT_NAME ASC"
    );

    let stmt = session
        .prepare(&query_sql)
        .await
        .map_err(|e| anyhow::anyhow!("failed to prepare discovery query: {e}"))?;

    let rows = stmt
        .query(&owner_upper.as_str())
        .await
        .map_err(|e| anyhow::anyhow!("failed to execute discovery query: {e}"))?;

    let mut discovered = Vec::new();

    while let Some(row) = rows.next().await.map_err(|e| anyhow::anyhow!("failed to fetch discovery row: {e}"))? {
        let obj_owner: String = row
            .get(0)
            .map_err(|e| anyhow::anyhow!("failed to read OWNER from ALL_OBJECTS: {e}"))?;
        let obj_name: String = row
            .get(1)
            .map_err(|e| anyhow::anyhow!("failed to read OBJECT_NAME from ALL_OBJECTS: {e}"))?;
        let obj_type_str: String = row
            .get(2)
            .map_err(|e| anyhow::anyhow!("failed to read OBJECT_TYPE from ALL_OBJECTS: {e}"))?;
        let status: String = row
            .get(3)
            .unwrap_or_else(|_| "VALID".to_string());

        let obj_type = match obj_type_str.trim().to_ascii_uppercase().as_str() {
            "TABLE" => ObjectType::Table,
            "VIEW" => ObjectType::View,
            "FUNCTION" => ObjectType::Function,
            "PROCEDURE" => ObjectType::Procedure,
            "PACKAGE" => ObjectType::Package,
            "INDEX" => ObjectType::Index,
            "TRIGGER" => ObjectType::Trigger,
            "SYNONYM" => ObjectType::Synonym,
            other => {
                tracing::debug!("Skipping unsupported object type '{other}' for {obj_owner}.{obj_name}");
                continue;
            }
        };

        discovered.push(DiscoveredObject::new(
            ObjectKey::new(obj_owner, obj_name),
            obj_type,
            status,
        ));
    }

    tracing::info!(
        owner = %owner_upper,
        discovered_count = discovered.len(),
        "Schema object discovery completed."
    );

    Ok(discovered)
}

/// Evaluates a list of discovered objects against filter rules, partitioning into
/// accepted extraction jobs and skipped objects.
///
/// Semantics conform strictly to FRD.md §6 and SRS.md §5.1:
/// - Exclusion takes precedence over inclusion.
/// - Matches are tested against `OWNER.NAME` and `NAME`.
#[must_use]
pub fn filter_discovery(
    discovered: Vec<DiscoveredObject>,
    filter: &FilterConfig,
) -> (Vec<ExtractionJob>, Vec<DiscoveredObject>) {
    let mut accepted = Vec::new();
    let mut skipped = Vec::new();

    for obj in discovered {
        let canonical = obj.canonical_name();
        let short_name = &obj.key.name;

        // An object is included if its canonical name OR short name passes the filter
        let is_included = filter.is_included(&canonical) || filter.is_included(short_name);

        if is_included {
            accepted.push(ExtractionJob::new(obj));
        } else {
            skipped.push(obj);
        }
    }

    (accepted, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_filter_discovery_partitioning() {
        let objects = vec![
            DiscoveredObject::new(ObjectKey::new("HR", "EMPLOYEES"), ObjectType::Table, "VALID"),
            DiscoveredObject::new(ObjectKey::new("HR", "DEPARTMENTS"), ObjectType::Table, "VALID"),
            DiscoveredObject::new(ObjectKey::new("HR", "TMP_AUDIT"), ObjectType::Table, "VALID"),
            DiscoveredObject::new(ObjectKey::new("HR", "GET_EMP"), ObjectType::Function, "VALID"),
        ];

        let filter = FilterConfig {
            include: vec!["HR.*".to_string()],
            exclude: vec!["*TMP*".to_string()],
        };

        let (jobs, skipped) = filter_discovery(objects, &filter);

        assert_eq!(jobs.len(), 3);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].key.name, "TMP_AUDIT");
        assert_eq!(jobs[0].object.key.name, "EMPLOYEES");
    }

    #[test]
    fn test_canonical_name() {
        let obj = DiscoveredObject::new(ObjectKey::new("SCOTT", "EMP"), ObjectType::Table, "VALID");
        assert_eq!(obj.canonical_name(), "SCOTT.EMP");
        assert_eq!(obj.to_string(), "Table SCOTT.EMP [VALID]");
    }
}
