use std::collections::BTreeMap;
use std::fmt;
use serde::{Deserialize, Serialize};

use super::ObjectKey;

/// Physical database relationship types recognized by `oradoc`.
///
/// Ref: SRS.md §12 (Physical relationships), FRD.md §2 UC-06, §9.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhysicalRelationType {
    /// Foreign key constraint connecting child table to parent table.
    ForeignKey,
    /// Physical index defined on and belonging to a table.
    IndexToTable,
    /// Trigger defined on and firing on a table or view.
    TriggerToTable,
    /// Direct object dependency (e.g. View -> Table, Routine -> Table, Package -> Object).
    DependsOn,
    /// Synonym pointing to a target object.
    PointsTo,
}

impl PhysicalRelationType {
    /// Returns the human-readable canonical display label.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::ForeignKey => "Foreign key",
            Self::IndexToTable => "Index to table",
            Self::TriggerToTable => "Trigger to table",
            Self::DependsOn => "Depends on",
            Self::PointsTo => "Points to",
        }
    }

    /// Returns the Oracle uppercase terminology matching documentation.
    #[must_use]
    pub const fn as_oracle_type(&self) -> &'static str {
        match self {
            Self::ForeignKey => "FOREIGN KEY",
            Self::IndexToTable => "INDEX → TABLE",
            Self::TriggerToTable => "TRIGGER → TABLE",
            Self::DependsOn => "OBJECT DEPENDENCY",
            Self::PointsTo => "SYNONYM → TARGET",
        }
    }
}

impl fmt::Display for PhysicalRelationType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.label())
    }
}

/// Represents an explicit, atomic physical relationship between database objects.
///
/// Ref: SRS.md §11, §12, §21; FRD.md UC-06, §9.
/// All collections inside `Relationship` use deterministic ordering to ensure
/// byte-for-byte reproducibility across runs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Relationship {
    /// Source object identifier (e.g., child table, index, trigger, dependent routine, synonym).
    pub source: ObjectKey,
    /// Target object identifier (e.g., referenced table, base table, referenced dependency).
    pub target: ObjectKey,
    /// Concrete physical relationship category.
    pub rel_type: PhysicalRelationType,
    /// Source column names involved in this relationship (e.g., foreign key columns, index columns).
    pub source_columns: Vec<String>,
    /// Target column names involved in this relationship (e.g., primary/unique key columns).
    pub target_columns: Vec<String>,
    /// Deterministic metadata key-value pairs (e.g., constraint name, delete rule, dependency type).
    pub metadata: BTreeMap<String, String>,
}

impl Relationship {
    /// Creates a generic physical relationship between source and target objects.
    #[must_use]
    pub fn new(source: ObjectKey, target: ObjectKey, rel_type: PhysicalRelationType) -> Self {
        Self {
            source,
            target,
            rel_type,
            source_columns: Vec::new(),
            target_columns: Vec::new(),
            metadata: BTreeMap::new(),
        }
    }

    /// Constructs a Foreign Key relationship between tables.
    #[must_use]
    pub fn foreign_key(
        source_table: ObjectKey,
        target_table: ObjectKey,
        source_cols: Vec<String>,
        target_cols: Vec<String>,
        constraint_name: Option<String>,
    ) -> Self {
        let mut metadata = BTreeMap::new();
        if let Some(c_name) = constraint_name {
            metadata.insert("constraint_name".to_string(), c_name);
        }

        Self {
            source: source_table,
            target: target_table,
            rel_type: PhysicalRelationType::ForeignKey,
            source_columns: source_cols,
            target_columns: target_cols,
            metadata,
        }
    }

    /// Constructs an Index to Table relationship.
    #[must_use]
    pub fn index_to_table(index_key: ObjectKey, table_key: ObjectKey, columns: Vec<String>) -> Self {
        Self {
            source: index_key,
            target: table_key,
            rel_type: PhysicalRelationType::IndexToTable,
            source_columns: columns,
            target_columns: Vec::new(),
            metadata: BTreeMap::new(),
        }
    }

    /// Constructs a Trigger to Table relationship.
    #[must_use]
    pub fn trigger_to_table(trigger_key: ObjectKey, table_key: ObjectKey) -> Self {
        Self {
            source: trigger_key,
            target: table_key,
            rel_type: PhysicalRelationType::TriggerToTable,
            source_columns: Vec::new(),
            target_columns: Vec::new(),
            metadata: BTreeMap::new(),
        }
    }

    /// Constructs a direct Object Dependency relationship (e.g. PL/SQL -> Table).
    #[must_use]
    pub fn depends_on(source: ObjectKey, target: ObjectKey) -> Self {
        Self {
            source,
            target,
            rel_type: PhysicalRelationType::DependsOn,
            source_columns: Vec::new(),
            target_columns: Vec::new(),
            metadata: BTreeMap::new(),
        }
    }

    /// Constructs a Synonym to Target relationship.
    #[must_use]
    pub fn points_to(synonym_key: ObjectKey, target_key: ObjectKey) -> Self {
        Self {
            source: synonym_key,
            target: target_key,
            rel_type: PhysicalRelationType::PointsTo,
            source_columns: Vec::new(),
            target_columns: Vec::new(),
            metadata: BTreeMap::new(),
        }
    }

    /// Returns the associated constraint name if present in metadata.
    #[must_use]
    pub fn constraint_name(&self) -> Option<&str> {
        self.metadata.get("constraint_name").map(String::as_str)
    }

    /// Adds a metadata entry fluently.
    #[must_use]
    pub fn with_metadata(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.metadata.insert(key.into(), value.into());
        self
    }
}

impl fmt::Display for Relationship {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} --[{}]--> {}",
            self.source,
            self.rel_type,
            self.target
        )
    }
}
