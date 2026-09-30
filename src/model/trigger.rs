use std::collections::{BTreeMap, BTreeSet};
use serde::{Deserialize, Serialize};

use super::ObjectKey;

/// Represents an Oracle database trigger.
///
/// Ref: SRS.md §10, §11; FRD.md §3.7.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    /// Canonical identity of the trigger (owner and trigger name).
    pub key: ObjectKey,
    /// Canonical identity of the base object (table or view) the trigger is attached to.
    pub base_object: Option<ObjectKey>,
    /// Trigger type classification (e.g., "BEFORE EACH ROW", "AFTER STATEMENT", "INSTEAD OF").
    pub trigger_type: String,
    /// Triggering DML/DDL events (e.g., "INSERT", "UPDATE", "DELETE", "INSERT OR UPDATE").
    pub triggering_event: String,
    /// Trigger timing (e.g., "BEFORE", "AFTER", "INSTEAD OF").
    pub timing: Option<String>,
    /// Trigger status (e.g., "ENABLED", "DISABLED").
    pub status: Option<String>,
    /// Raw Oracle trigger DDL extracted via `DBMS_METADATA.GET_DDL('TRIGGER', ...)`.
    pub ddl: Option<String>,
    /// Referenced database objects extracted from `ALL_DEPENDENCIES`.
    pub dependencies: BTreeSet<ObjectKey>,
    /// Optional documentation comment.
    pub comment: Option<String>,
    /// Deterministic metadata key-value pairs.
    pub metadata: BTreeMap<String, String>,
}

impl Trigger {
    /// Creates a new `Trigger` model instance.
    #[must_use]
    pub fn new(
        key: ObjectKey,
        base_object: Option<ObjectKey>,
        trigger_type: impl Into<String>,
        triggering_event: impl Into<String>,
    ) -> Self {
        Self {
            key,
            base_object,
            trigger_type: trigger_type.into(),
            triggering_event: triggering_event.into(),
            timing: None,
            status: None,
            ddl: None,
            dependencies: BTreeSet::new(),
            comment: None,
            metadata: BTreeMap::new(),
        }
    }

    /// Adds a referenced dependency key deterministically.
    pub fn add_dependency(&mut self, dep: ObjectKey) {
        self.dependencies.insert(dep);
    }
}
