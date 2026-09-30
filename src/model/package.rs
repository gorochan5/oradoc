use std::collections::{BTreeMap, BTreeSet};
use serde::{Deserialize, Serialize};

use super::ObjectKey;

/// Represents an Oracle PL/SQL package, maintaining specification and body as distinct DDL artefacts.
///
/// Ref: SRS.md §10, §11, §13; FRD.md §3.5.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    /// Canonical identity of the package (owner and package name).
    pub key: ObjectKey,
    /// Raw Oracle package specification DDL extracted via `DBMS_METADATA.GET_DDL('PACKAGE_SPEC', ...)`.
    pub spec_ddl: Option<String>,
    /// Raw Oracle package body DDL extracted via `DBMS_METADATA.GET_DDL('PACKAGE_BODY', ...)`.
    pub body_ddl: Option<String>,
    /// Compilation status of package specification ("VALID", "INVALID").
    pub status_spec: Option<String>,
    /// Compilation status of package body ("VALID", "INVALID").
    pub status_body: Option<String>,
    /// Combined referenced dependencies extracted from `ALL_DEPENDENCIES`.
    pub dependencies: BTreeSet<ObjectKey>,
    /// Discovered subprogram names declared or defined within the package.
    pub subprograms: Vec<String>,
    /// Optional schema documentation or header comment.
    pub comment: Option<String>,
    /// Deterministic metadata key-value pairs.
    pub metadata: BTreeMap<String, String>,
}

impl Package {
    /// Creates a new `Package` model instance.
    #[must_use]
    pub fn new(key: ObjectKey) -> Self {
        Self {
            key,
            spec_ddl: None,
            body_ddl: None,
            status_spec: None,
            status_body: None,
            dependencies: BTreeSet::new(),
            subprograms: Vec::new(),
            comment: None,
            metadata: BTreeMap::new(),
        }
    }

    /// Sets the package specification DDL.
    #[must_use]
    pub fn with_spec_ddl(mut self, ddl: impl Into<String>) -> Self {
        self.spec_ddl = Some(ddl.into());
        self
    }

    /// Sets the package body DDL.
    #[must_use]
    pub fn with_body_ddl(mut self, ddl: impl Into<String>) -> Self {
        self.body_ddl = Some(ddl.into());
        self
    }

    /// Returns `true` if specification DDL is present.
    #[must_use]
    pub const fn has_spec(&self) -> bool {
        self.spec_ddl.is_some()
    }

    /// Returns `true` if body DDL is present.
    #[must_use]
    pub const fn has_body(&self) -> bool {
        self.body_ddl.is_some()
    }

    /// Adds a referenced dependency key deterministically.
    pub fn add_dependency(&mut self, dep: ObjectKey) {
        self.dependencies.insert(dep);
    }
}
