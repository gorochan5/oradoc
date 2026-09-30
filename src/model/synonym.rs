use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};

use super::ObjectKey;

/// Represents an Oracle synonym (public or private).
///
/// Ref: SRS.md §10, §11; FRD.md §3.8.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Synonym {
    /// Canonical identity of the synonym (owner and synonym name).
    pub key: ObjectKey,
    /// Canonical identity of the target object being pointed to.
    pub target: ObjectKey,
    /// Database link name if pointing to a remote Oracle database.
    pub db_link: Option<String>,
    /// Indicates whether this is a PUBLIC synonym or private to a schema.
    pub is_public: bool,
    /// Object type of the target object if known (e.g., "TABLE", "VIEW").
    pub target_type: Option<String>,
    /// Optional documentation comment.
    pub comment: Option<String>,
    /// Raw Oracle synonym DDL extracted via `DBMS_METADATA.GET_DDL('SYNONYM', ...)`.
    pub ddl: Option<String>,
    /// Deterministic metadata key-value pairs.
    pub metadata: BTreeMap<String, String>,
}

impl Synonym {
    /// Creates a new private synonym.
    #[must_use]
    pub fn new(key: ObjectKey, target: ObjectKey) -> Self {
        let is_public = key.owner.eq_ignore_ascii_case("PUBLIC");
        Self {
            key,
            target,
            db_link: None,
            is_public,
            target_type: None,
            comment: None,
            ddl: None,
            metadata: BTreeMap::new(),
        }
    }

    /// Creates a new public synonym.
    #[must_use]
    pub fn public(name: impl Into<String>, target: ObjectKey) -> Self {
        Self {
            key: ObjectKey::new("PUBLIC", name),
            target,
            db_link: None,
            is_public: true,
            target_type: None,
            comment: None,
            ddl: None,
            metadata: BTreeMap::new(),
        }
    }

    /// Returns the target object key.
    #[must_use]
    pub fn points_to(&self) -> &ObjectKey {
        &self.target
    }
}
