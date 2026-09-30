use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use serde::{Deserialize, Serialize};

use super::ObjectKey;

/// Oracle constraint type classification.
///
/// Ref: Oracle `ALL_CONSTRAINTS.CONSTRAINT_TYPE`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConstraintType {
    /// Primary key constraint ('P').
    PrimaryKey,
    /// Foreign key / referential integrity constraint ('R').
    ForeignKey,
    /// Unique key constraint ('U').
    Unique,
    /// Check constraint ('C').
    Check,
    /// Check constraint specifically enforcing NOT NULL.
    NotNull,
    /// Other / vendor-specific constraint type code.
    Other(String),
}

impl ConstraintType {
    /// Maps Oracle `CONSTRAINT_TYPE` single-character code to typed enum.
    #[must_use]
    pub fn from_oracle_code(code: &str, search_condition: Option<&str>) -> Self {
        match code.trim().to_ascii_uppercase().as_str() {
            "P" => Self::PrimaryKey,
            "R" => Self::ForeignKey,
            "U" => Self::Unique,
            "C" => {
                if search_condition
                    .is_some_and(|cond| cond.to_ascii_uppercase().contains("IS NOT NULL"))
                {
                    return Self::NotNull;
                }
                Self::Check
            }
            other => Self::Other(other.to_string()),
        }
    }

    /// Returns human-readable constraint category label.
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::PrimaryKey => "PRIMARY KEY",
            Self::ForeignKey => "FOREIGN KEY",
            Self::Unique => "UNIQUE",
            Self::Check => "CHECK",
            Self::NotNull => "NOT NULL",
            Self::Other(other) => other.as_str(),
        }
    }
}

impl fmt::Display for ConstraintType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.label())
    }
}

/// Represents a table or view column.
///
/// Ref: SRS.md §11; FRD.md UC-05, §8.2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    /// Column name in uppercase canonical form.
    pub name: String,
    /// Full data type definition (e.g., `VARCHAR2(50)`, `NUMBER(12,2)`, `DATE`, `CLOB`).
    pub data_type: String,
    /// Whether the column allows NULL values.
    pub nullable: bool,
    /// 1-based ordinal position of column in the table definition.
    pub position: u32,
    /// Default value expression if defined.
    pub data_default: Option<String>,
    /// Column comment / documentation extracted from `ALL_COL_COMMENTS`.
    pub comment: Option<String>,
    /// Column data length in bytes.
    pub data_length: Option<u32>,
    /// Column numeric precision if applicable.
    pub data_precision: Option<i32>,
    /// Column numeric scale if applicable.
    pub data_scale: Option<i32>,
    /// Deterministic metadata key-value pairs.
    pub metadata: BTreeMap<String, String>,
}

impl Column {
    /// Creates a new `Column` with essential attributes.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        data_type: impl Into<String>,
        nullable: bool,
        position: u32,
    ) -> Self {
        Self {
            name: name.into(),
            data_type: data_type.into(),
            nullable,
            position,
            data_default: None,
            comment: None,
            data_length: None,
            data_precision: None,
            data_scale: None,
            metadata: BTreeMap::new(),
        }
    }

    /// Sets documentation comment fluently.
    #[must_use]
    pub fn with_comment(mut self, comment: impl Into<String>) -> Self {
        self.comment = Some(comment.into());
        self
    }

    /// Sets default expression fluently.
    #[must_use]
    pub fn with_default(mut self, default: impl Into<String>) -> Self {
        self.data_default = Some(default.into());
        self
    }
}

/// Represents a constraint defined on a table.
///
/// Ref: SRS.md §11; FRD.md UC-05, §8.2, §9.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Constraint {
    /// Constraint name.
    pub name: String,
    /// Type of constraint (Primary Key, Foreign Key, Unique, Check, NotNull, etc.).
    pub constraint_type: ConstraintType,
    /// Ordered list of columns belonging to this constraint.
    pub columns: Vec<String>,
    /// Check condition expression SQL for CHECK constraints.
    pub search_condition: Option<String>,
    /// Referenced owner for Foreign Key constraints.
    pub r_owner: Option<String>,
    /// Referenced constraint name for Foreign Key constraints.
    pub r_constraint_name: Option<String>,
    /// Referenced parent table key for Foreign Key constraints.
    pub r_table_key: Option<ObjectKey>,
    /// Referenced parent table columns for Foreign Key constraints.
    pub r_columns: Vec<String>,
    /// Foreign key delete rule ("CASCADE", "SET NULL", "NO ACTION").
    pub delete_rule: Option<String>,
    /// Constraint enablement status ("ENABLED", "DISABLED").
    pub status: Option<String>,
    /// Constraint validation status ("VALIDATED", "NOT VALIDATED").
    pub validated: Option<String>,
    /// Deterministic metadata key-value pairs.
    pub metadata: BTreeMap<String, String>,
}

impl Constraint {
    /// Creates a generic constraint.
    #[must_use]
    pub fn new(name: impl Into<String>, constraint_type: ConstraintType) -> Self {
        Self {
            name: name.into(),
            constraint_type,
            columns: Vec::new(),
            search_condition: None,
            r_owner: None,
            r_constraint_name: None,
            r_table_key: None,
            r_columns: Vec::new(),
            delete_rule: None,
            status: None,
            validated: None,
            metadata: BTreeMap::new(),
        }
    }

    /// Creates a Primary Key constraint.
    #[must_use]
    pub fn primary_key(name: impl Into<String>, columns: Vec<String>) -> Self {
        Self {
            name: name.into(),
            constraint_type: ConstraintType::PrimaryKey,
            columns,
            search_condition: None,
            r_owner: None,
            r_constraint_name: None,
            r_table_key: None,
            r_columns: Vec::new(),
            delete_rule: None,
            status: Some("ENABLED".to_string()),
            validated: Some("VALIDATED".to_string()),
            metadata: BTreeMap::new(),
        }
    }

    /// Creates a Foreign Key constraint.
    #[must_use]
    pub fn foreign_key(
        name: impl Into<String>,
        columns: Vec<String>,
        r_table_key: ObjectKey,
        r_columns: Vec<String>,
    ) -> Self {
        Self {
            name: name.into(),
            constraint_type: ConstraintType::ForeignKey,
            columns,
            search_condition: None,
            r_owner: Some(r_table_key.owner.clone()),
            r_constraint_name: None,
            r_table_key: Some(r_table_key),
            r_columns,
            delete_rule: None,
            status: Some("ENABLED".to_string()),
            validated: Some("VALIDATED".to_string()),
            metadata: BTreeMap::new(),
        }
    }

    /// Creates a Unique constraint.
    #[must_use]
    pub fn unique(name: impl Into<String>, columns: Vec<String>) -> Self {
        Self {
            name: name.into(),
            constraint_type: ConstraintType::Unique,
            columns,
            search_condition: None,
            r_owner: None,
            r_constraint_name: None,
            r_table_key: None,
            r_columns: Vec::new(),
            delete_rule: None,
            status: Some("ENABLED".to_string()),
            validated: Some("VALIDATED".to_string()),
            metadata: BTreeMap::new(),
        }
    }

    /// Creates a Check constraint.
    #[must_use]
    pub fn check(name: impl Into<String>, condition: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            constraint_type: ConstraintType::Check,
            columns: Vec::new(),
            search_condition: Some(condition.into()),
            r_owner: None,
            r_constraint_name: None,
            r_table_key: None,
            r_columns: Vec::new(),
            delete_rule: None,
            status: Some("ENABLED".to_string()),
            validated: Some("VALIDATED".to_string()),
            metadata: BTreeMap::new(),
        }
    }
}

/// Represents an Oracle relational table (or view if represented structurally).
///
/// Ref: SRS.md §11; FRD.md UC-05, §3.1, §3.2, §8.2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    /// Canonical identity of the table (owner and table name).
    pub key: ObjectKey,
    /// Table comment / description extracted from `ALL_TAB_COMMENTS`.
    pub comment: Option<String>,
    /// Ordered list of columns.
    pub columns: Vec<Column>,
    /// Constraints defined on this table.
    pub constraints: Vec<Constraint>,
    /// Canonical keys of indexes defined on this table.
    pub indexes: BTreeSet<ObjectKey>,
    /// Canonical keys of triggers defined on this table.
    pub triggers: BTreeSet<ObjectKey>,
    /// Canonical keys of objects this table/view depends on.
    pub dependencies: BTreeSet<ObjectKey>,
    /// Canonical keys of objects that reference this table.
    pub referenced_by: BTreeSet<ObjectKey>,
    /// Raw Oracle DDL extracted via `DBMS_METADATA.GET_DDL('TABLE' | 'VIEW', ...)`.
    pub ddl: Option<String>,
    /// True if this entity represents a view rather than a physical table.
    pub is_view: bool,
    /// Storage tablespace name if applicable.
    pub tablespace_name: Option<String>,
    /// Deterministic metadata key-value pairs.
    pub metadata: BTreeMap<String, String>,
}

impl Table {
    /// Creates a new physical relational table model instance.
    #[must_use]
    pub fn new(key: ObjectKey) -> Self {
        Self {
            key,
            comment: None,
            columns: Vec::new(),
            constraints: Vec::new(),
            indexes: BTreeSet::new(),
            triggers: BTreeSet::new(),
            dependencies: BTreeSet::new(),
            referenced_by: BTreeSet::new(),
            ddl: None,
            is_view: false,
            tablespace_name: None,
            metadata: BTreeMap::new(),
        }
    }

    /// Creates a new view model instance.
    #[must_use]
    pub fn view(key: ObjectKey) -> Self {
        Self {
            key,
            comment: None,
            columns: Vec::new(),
            constraints: Vec::new(),
            indexes: BTreeSet::new(),
            triggers: BTreeSet::new(),
            dependencies: BTreeSet::new(),
            referenced_by: BTreeSet::new(),
            ddl: None,
            is_view: true,
            tablespace_name: None,
            metadata: BTreeMap::new(),
        }
    }

    /// Looks up a column by case-insensitive name.
    #[must_use]
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Returns all primary key constraints.
    #[must_use]
    pub fn primary_key(&self) -> Option<&Constraint> {
        self.constraints
            .iter()
            .find(|c| matches!(c.constraint_type, ConstraintType::PrimaryKey))
    }

    /// Returns an iterator over foreign key constraints.
    pub fn foreign_keys(&self) -> impl Iterator<Item = &Constraint> {
        self.constraints
            .iter()
            .filter(|c| matches!(c.constraint_type, ConstraintType::ForeignKey))
    }

    /// Adds a column, maintaining position order.
    pub fn add_column(&mut self, column: Column) {
        self.columns.push(column);
        self.columns.sort_by_key(|c| c.position);
    }

    /// Adds a constraint deterministically.
    pub fn add_constraint(&mut self, constraint: Constraint) {
        self.constraints.push(constraint);
        self.constraints.sort_by(|a, b| a.name.cmp(&b.name));
    }
}
