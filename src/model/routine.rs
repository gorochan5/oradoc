use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use serde::{Deserialize, Serialize};

use super::ObjectKey;

/// Routine type classification: Function or Procedure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RoutineType {
    Function,
    Procedure,
}

impl RoutineType {
    /// Returns the Oracle DDL object type identifier.
    #[must_use]
    pub const fn ddl_type_name(&self) -> &'static str {
        match self {
            Self::Function => "FUNCTION",
            Self::Procedure => "PROCEDURE",
        }
    }
}

impl fmt::Display for RoutineType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Function => write!(f, "Function"),
            Self::Procedure => write!(f, "Procedure"),
        }
    }
}

/// Parameter mode in routine signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ParameterMode {
    In,
    Out,
    InOut,
}

impl fmt::Display for ParameterMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::In => write!(f, "IN"),
            Self::Out => write!(f, "OUT"),
            Self::InOut => write!(f, "IN OUT"),
        }
    }
}

/// Represents a parameter in a routine signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineParameter {
    /// Parameter identifier name.
    pub name: String,
    /// 1-based parameter position in the argument list.
    pub position: u32,
    /// Data type specification.
    pub data_type: String,
    /// In/Out direction mode.
    pub in_out: ParameterMode,
    /// Default argument value expression if defined.
    pub default_value: Option<String>,
}

/// Represents a standalone Oracle stored procedure or function.
///
/// Ref: SRS.md §10, §11; FRD.md §3.3, §3.4.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Routine {
    /// Canonical identity of the routine (owner and object name).
    pub key: ObjectKey,
    /// Whether this routine is a Function or Procedure.
    pub routine_type: RoutineType,
    /// Compilation status ("VALID", "INVALID").
    pub status: Option<String>,
    /// Raw DDL extracted via `DBMS_METADATA.GET_DDL('FUNCTION' | 'PROCEDURE', ...)`.
    pub ddl: Option<String>,
    /// Structural dependencies extracted from `ALL_DEPENDENCIES`.
    pub dependencies: BTreeSet<ObjectKey>,
    /// Ordered list of formal parameters.
    pub parameters: Vec<RoutineParameter>,
    /// Return type for functions (`None` for procedures).
    pub return_type: Option<String>,
    /// Optional documentation comment.
    pub comment: Option<String>,
    /// Deterministic metadata key-value pairs.
    pub metadata: BTreeMap<String, String>,
}

impl Routine {
    /// Creates a new function routine.
    #[must_use]
    pub fn function(key: ObjectKey, return_type: Option<String>) -> Self {
        Self {
            key,
            routine_type: RoutineType::Function,
            status: None,
            ddl: None,
            dependencies: BTreeSet::new(),
            parameters: Vec::new(),
            return_type,
            comment: None,
            metadata: BTreeMap::new(),
        }
    }

    /// Creates a new procedure routine.
    #[must_use]
    pub fn procedure(key: ObjectKey) -> Self {
        Self {
            key,
            routine_type: RoutineType::Procedure,
            status: None,
            ddl: None,
            dependencies: BTreeSet::new(),
            parameters: Vec::new(),
            return_type: None,
            comment: None,
            metadata: BTreeMap::new(),
        }
    }

    /// Returns `true` if this routine is a function.
    #[must_use]
    pub fn is_function(&self) -> bool {
        matches!(self.routine_type, RoutineType::Function)
    }

    /// Returns `true` if this routine is a procedure.
    #[must_use]
    pub fn is_procedure(&self) -> bool {
        matches!(self.routine_type, RoutineType::Procedure)
    }

    /// Adds a referenced dependency key deterministically.
    pub fn add_dependency(&mut self, dep: ObjectKey) {
        self.dependencies.insert(dep);
    }

    /// Sets the DDL and returns self for fluent builder construction.
    #[must_use]
    pub fn with_ddl(mut self, ddl: impl Into<String>) -> Self {
        self.ddl = Some(ddl.into());
        self
    }
}
