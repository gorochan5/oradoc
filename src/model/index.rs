use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};

use super::ObjectKey;

/// Represents a single indexed column within an Oracle index.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct IndexColumn {
    /// Column name (or generated name for function-based expressions).
    pub name: String,
    /// 1-based ordinal position of the column within the index.
    pub position: u32,
    /// Sort order ("ASC" or "DESC").
    pub descend: String,
    /// Optional expression SQL for function-based indexes.
    pub expression: Option<String>,
}

impl IndexColumn {
    /// Creates a standard index column.
    #[must_use]
    pub fn new(name: impl Into<String>, position: u32, descend: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            position,
            descend: descend.into(),
            expression: None,
        }
    }

    /// Creates an index column based on an expression.
    #[must_use]
    pub fn expression(
        name: impl Into<String>,
        position: u32,
        descend: impl Into<String>,
        expression: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            position,
            descend: descend.into(),
            expression: Some(expression.into()),
        }
    }
}

/// Represents an Oracle physical or logical index.
///
/// Ref: SRS.md §10, §11; FRD.md §3.6.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    /// Canonical identity of the index (owner and index name).
    pub key: ObjectKey,
    /// Canonical identity of the owning/base table.
    pub table_key: ObjectKey,
    /// Index type (e.g., "NORMAL", "BITMAP", "LOB", "DOMAIN", "IOT - TOP").
    pub index_type: String,
    /// True if the index enforces uniqueness.
    pub is_unique: bool,
    /// Ordered list of columns included in the index.
    pub columns: Vec<IndexColumn>,
    /// Index status (e.g., "VALID", "UNUSABLE").
    pub status: Option<String>,
    /// Storage tablespace if known.
    pub tablespace_name: Option<String>,
    /// Raw Oracle DDL extracted via `DBMS_METADATA.GET_DDL('INDEX', ...)`.
    pub ddl: Option<String>,
    /// Optional index documentation or comment.
    pub comment: Option<String>,
    /// Deterministic metadata key-value pairs for vendor-specific properties.
    pub metadata: BTreeMap<String, String>,
}

impl Index {
    /// Creates a new `Index` model instance.
    #[must_use]
    pub fn new(
        key: ObjectKey,
        table_key: ObjectKey,
        index_type: impl Into<String>,
        is_unique: bool,
    ) -> Self {
        Self {
            key,
            table_key,
            index_type: index_type.into(),
            is_unique,
            columns: Vec::new(),
            status: None,
            tablespace_name: None,
            ddl: None,
            comment: None,
            metadata: BTreeMap::new(),
        }
    }

    /// Returns a slice of column names in index order.
    #[must_use]
    pub fn column_names(&self) -> Vec<&str> {
        self.columns.iter().map(|c| c.name.as_str()).collect()
    }
}
