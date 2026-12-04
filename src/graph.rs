//! Relationship graph synthesis and physical dependency resolution for `oradoc`.
//!
//! Complies with:
//! - SRS.md §11 (Internal Domain Model)
//! - SRS.md §12 (Relationship Model: physical database relationships)
//! - FRD.md §2 UC-06 (Build relationships)
//! - FRD.md §9 (Relationship Document Format)
//! - FRD.md §22 (Mermaid/Graphviz relationship graphs, JSON output)
//!
//! This module ingests structural metadata (tables, constraints, indexes, triggers,
//! views, PL/SQL routines, and synonyms), resolves directed physical relationships,
//! maintains deterministic edge ordering `(source, target, rel_type)`, and handles
//! missing or external target references gracefully without crashing.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use crate::model::{self as core_model, ObjectKey, SchemaModel};

// -----------------------------------------------------------------------------
// Type Aliases for Internal Indexing
// -----------------------------------------------------------------------------

type PkUkEntry = (Option<String>, String, Vec<String>);
type PkUkIndex = BTreeMap<(Option<String>, String), PkUkEntry>;

// -----------------------------------------------------------------------------
// Object Types & Identifiers
// -----------------------------------------------------------------------------

/// Supported Oracle database object types in `oradoc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectType {
    Table,
    View,
    Function,
    Procedure,
    Package,
    PackageSpec,
    PackageBody,
    Index,
    Trigger,
    Synonym,
    Sequence,
    Other,
}

impl ObjectType {
    /// Human-readable title-cased name for markdown generation.
    #[must_use]
    pub const fn display_name(&self) -> &'static str {
        match self {
            Self::Table => "Table",
            Self::View => "View",
            Self::Function => "Function",
            Self::Procedure => "Procedure",
            Self::Package => "Package",
            Self::PackageSpec => "Package Spec",
            Self::PackageBody => "Package Body",
            Self::Index => "Index",
            Self::Trigger => "Trigger",
            Self::Synonym => "Synonym",
            Self::Sequence => "Sequence",
            Self::Other => "Object",
        }
    }

    /// Machine-readable snake_case identifier.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::View => "view",
            Self::Function => "function",
            Self::Procedure => "procedure",
            Self::Package => "package",
            Self::PackageSpec => "package_spec",
            Self::PackageBody => "package_body",
            Self::Index => "index",
            Self::Trigger => "trigger",
            Self::Synonym => "synonym",
            Self::Sequence => "sequence",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for ObjectType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display_name())
    }
}

impl FromStr for ObjectType {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let upper = s.trim().to_ascii_uppercase();
        Ok(match upper.as_str() {
            "TABLE" => Self::Table,
            "VIEW" => Self::View,
            "FUNCTION" => Self::Function,
            "PROCEDURE" => Self::Procedure,
            "PACKAGE" => Self::Package,
            "PACKAGE SPEC" | "PACKAGE_SPEC" => Self::PackageSpec,
            "PACKAGE BODY" | "PACKAGE_BODY" => Self::PackageBody,
            "INDEX" => Self::Index,
            "TRIGGER" => Self::Trigger,
            "SYNONYM" => Self::Synonym,
            "SEQUENCE" => Self::Sequence,
            _ => Self::Other,
        })
    }
}

impl From<core_model::ObjectType> for ObjectType {
    fn from(ot: core_model::ObjectType) -> Self {
        match ot {
            core_model::ObjectType::Table => Self::Table,
            core_model::ObjectType::View => Self::View,
            core_model::ObjectType::Function => Self::Function,
            core_model::ObjectType::Procedure => Self::Procedure,
            core_model::ObjectType::Package => Self::Package,
            core_model::ObjectType::PackageSpec => Self::PackageSpec,
            core_model::ObjectType::PackageBody => Self::PackageBody,
            core_model::ObjectType::Index => Self::Index,
            core_model::ObjectType::Trigger => Self::Trigger,
            core_model::ObjectType::Synonym => Self::Synonym,
        }
    }
}

impl From<ObjectType> for core_model::ObjectType {
    fn from(ot: ObjectType) -> Self {
        match ot {
            ObjectType::Table => core_model::ObjectType::Table,
            ObjectType::View => core_model::ObjectType::View,
            ObjectType::Function => core_model::ObjectType::Function,
            ObjectType::Procedure => core_model::ObjectType::Procedure,
            ObjectType::Package => core_model::ObjectType::Package,
            ObjectType::PackageSpec => core_model::ObjectType::PackageSpec,
            ObjectType::PackageBody => core_model::ObjectType::PackageBody,
            ObjectType::Index => core_model::ObjectType::Index,
            ObjectType::Trigger => core_model::ObjectType::Trigger,
            ObjectType::Synonym => core_model::ObjectType::Synonym,
            ObjectType::Sequence | ObjectType::Other => core_model::ObjectType::Table,
        }
    }
}

/// Fully qualified reference to an Oracle database object.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ObjectRef {
    pub owner: Option<String>,
    pub name: String,
    pub object_type: ObjectType,
}

impl ObjectRef {
    pub fn new(
        owner: Option<impl Into<String>>,
        name: impl Into<String>,
        object_type: ObjectType,
    ) -> Self {
        Self {
            owner: owner.map(Into::into),
            name: name.into(),
            object_type,
        }
    }

    pub fn table(owner: Option<impl Into<String>>, name: impl Into<String>) -> Self {
        Self::new(owner, name, ObjectType::Table)
    }

    pub fn view(owner: Option<impl Into<String>>, name: impl Into<String>) -> Self {
        Self::new(owner, name, ObjectType::View)
    }

    pub fn function(owner: Option<impl Into<String>>, name: impl Into<String>) -> Self {
        Self::new(owner, name, ObjectType::Function)
    }

    pub fn procedure(owner: Option<impl Into<String>>, name: impl Into<String>) -> Self {
        Self::new(owner, name, ObjectType::Procedure)
    }

    pub fn package(owner: Option<impl Into<String>>, name: impl Into<String>) -> Self {
        Self::new(owner, name, ObjectType::Package)
    }

    pub fn index(owner: Option<impl Into<String>>, name: impl Into<String>) -> Self {
        Self::new(owner, name, ObjectType::Index)
    }

    pub fn trigger(owner: Option<impl Into<String>>, name: impl Into<String>) -> Self {
        Self::new(owner, name, ObjectType::Trigger)
    }

    pub fn synonym(owner: Option<impl Into<String>>, name: impl Into<String>) -> Self {
        Self::new(owner, name, ObjectType::Synonym)
    }

    /// Converts an `ObjectKey` and `ObjectType` into an `ObjectRef`.
    pub fn from_key(key: &ObjectKey, object_type: ObjectType) -> Self {
        let owner = if key.owner.is_empty() {
            None
        } else {
            Some(key.owner.clone())
        };
        Self::new(owner, key.name.clone(), object_type)
    }

    /// Converts this `ObjectRef` into a core domain `ObjectKey`.
    pub fn to_key(&self) -> ObjectKey {
        ObjectKey::new(self.owner.clone().unwrap_or_default(), self.name.clone())
    }

    /// Formats the object as canonical `SCHEMA.OBJECT` or `OBJECT`.
    pub fn canonical_id(&self) -> String {
        match &self.owner {
            Some(owner) if !owner.is_empty() => format!("{}.{}", owner, self.name),
            _ => self.name.clone(),
        }
    }

    /// Tests if this object reference matches another, allowing case-insensitive comparison
    /// on name and owner.
    pub fn matches_loosely(&self, other: &Self) -> bool {
        if self.object_type != other.object_type
            && self.object_type != ObjectType::Other
            && other.object_type != ObjectType::Other
        {
            return false;
        }
        if !self.name.eq_ignore_ascii_case(&other.name) {
            return false;
        }
        match (&self.owner, &other.owner) {
            (Some(o1), Some(o2)) => o1.eq_ignore_ascii_case(o2),
            _ => true,
        }
    }
}

impl fmt::Display for ObjectRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.canonical_id())
    }
}

// -----------------------------------------------------------------------------
// Directed Relationship Types & Edges
// -----------------------------------------------------------------------------

/// Physical directed relationship types derived from Oracle metadata.
///
/// Complies with SRS.md §12 and FRD.md §2 UC-06:
/// - Table -> Table: Foreign Keys
/// - Index -> Table: `belongs_to`
/// - Trigger -> Table: `fires_on`
/// - View/Routine/Package -> Table/View: `depends_on`
/// - Synonym -> Target: `points_to`
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationshipType {
    /// Foreign key constraint connecting child table to parent table.
    ForeignKey,
    /// Index belongs to owning table.
    BelongsTo,
    /// Trigger fires on base table/view.
    FiresOn,
    /// View or PL/SQL routine/package depends on underlying table/view/routine.
    DependsOn,
    /// Synonym points to target object.
    PointsTo,
}

impl RelationshipType {
    /// Human-readable phrase used in Markdown headers and sections (FRD.md §9).
    #[must_use]
    pub const fn display_name(&self) -> &'static str {
        match self {
            Self::ForeignKey => "Foreign key",
            Self::BelongsTo => "Belongs to",
            Self::FiresOn => "Fires on",
            Self::DependsOn => "Depends on",
            Self::PointsTo => "Points to",
        }
    }

    /// Standard machine identifier.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::ForeignKey => "foreign_key",
            Self::BelongsTo => "belongs_to",
            Self::FiresOn => "fires_on",
            Self::DependsOn => "depends_on",
            Self::PointsTo => "points_to",
        }
    }
}

impl fmt::Display for RelationshipType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display_name())
    }
}

impl From<core_model::PhysicalRelationType> for RelationshipType {
    fn from(rt: core_model::PhysicalRelationType) -> Self {
        match rt {
            core_model::PhysicalRelationType::ForeignKey => Self::ForeignKey,
            core_model::PhysicalRelationType::IndexToTable => Self::BelongsTo,
            core_model::PhysicalRelationType::TriggerToTable => Self::FiresOn,
            core_model::PhysicalRelationType::DependsOn => Self::DependsOn,
            core_model::PhysicalRelationType::PointsTo => Self::PointsTo,
        }
    }
}

impl From<RelationshipType> for core_model::PhysicalRelationType {
    fn from(rt: RelationshipType) -> Self {
        match rt {
            RelationshipType::ForeignKey => core_model::PhysicalRelationType::ForeignKey,
            RelationshipType::BelongsTo => core_model::PhysicalRelationType::IndexToTable,
            RelationshipType::FiresOn => core_model::PhysicalRelationType::TriggerToTable,
            RelationshipType::DependsOn => core_model::PhysicalRelationType::DependsOn,
            RelationshipType::PointsTo => core_model::PhysicalRelationType::PointsTo,
        }
    }
}

/// Metadata associated with a directed physical relationship.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
pub struct RelationshipMetadata {
    /// Oracle constraint name if foreign key (e.g. `FK_LEDGER_PRODUCT`).
    pub constraint_name: Option<String>,
    /// Source column name(s).
    pub source_columns: Vec<String>,
    /// Target column name(s).
    pub target_columns: Vec<String>,
    /// Delete action rule (e.g. `CASCADE`, `SET NULL`, `NO ACTION`).
    pub delete_rule: Option<String>,
    /// Indicates whether target object exists outside the extracted schema scope.
    pub is_external: bool,
    /// Additional deterministic key-value attributes (e.g. index uniqueness, trigger event).
    pub properties: BTreeMap<String, String>,
}

/// A directed edge in the relationship graph.
///
/// Order derivation guarantees deterministic ordering: `(source, target, rel_type, metadata)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RelationshipEdge {
    pub source: ObjectRef,
    pub target: ObjectRef,
    pub rel_type: RelationshipType,
    pub metadata: RelationshipMetadata,
}

impl RelationshipEdge {
    pub fn new(
        source: ObjectRef,
        target: ObjectRef,
        rel_type: RelationshipType,
        metadata: RelationshipMetadata,
    ) -> Self {
        Self {
            source,
            target,
            rel_type,
            metadata,
        }
    }

    /// Renders an atomic relationship Markdown document conforming strictly to FRD.md §9.
    pub fn to_markdown(&self) -> String {
        let mut md = String::new();
        md.push_str(&format!(
            "# Relationship: {} → {}\n\n",
            self.source.name, self.target.name
        ));

        md.push_str("## Type\n\n");
        md.push_str(&format!("{}\n\n", self.rel_type.display_name()));

        md.push_str("## Source\n\n");
        md.push_str(&format!(
            "- {}: {}\n",
            self.source.object_type.display_name(),
            self.source.name
        ));
        for col in &self.metadata.source_columns {
            md.push_str(&format!("- Column: {}\n", col));
        }
        md.push('\n');

        md.push_str("## Target\n\n");
        md.push_str(&format!(
            "- {}: {}\n",
            self.target.object_type.display_name(),
            self.target.name
        ));
        for col in &self.metadata.target_columns {
            md.push_str(&format!("- Column: {}\n", col));
        }

        if let Some(ref constraint) = self.metadata.constraint_name {
            md.push('\n');
            md.push_str("## Constraint\n\n");
            md.push_str(&format!("{}\n", constraint));
        }

        if let Some(ref delete_rule) = self.metadata.delete_rule {
            md.push('\n');
            md.push_str("## On Delete\n\n");
            md.push_str(&format!("{}\n", delete_rule));
        }

        if !self.metadata.properties.is_empty() {
            md.push('\n');
            md.push_str("## Properties\n\n");
            for (k, v) in &self.metadata.properties {
                md.push_str(&format!("- {}: {}\n", k, v));
            }
        }

        if self.metadata.is_external {
            md.push('\n');
            md.push_str("## Note\n\n");
            md.push_str("Target object is external to the extracted schema scope or unresolved.\n");
        }

        md
    }

    /// Computes deterministic filename for relationship document (e.g. `PRODUCTS.md`).
    pub fn suggested_filename(&self) -> String {
        if let Some(ref cname) = self.metadata.constraint_name {
            format!("{}_{}.md", self.target.name, cname)
        } else {
            format!("{}.md", self.target.name)
        }
    }
}

impl From<&RelationshipEdge> for core_model::Relationship {
    fn from(edge: &RelationshipEdge) -> Self {
        let rel_type = match edge.rel_type {
            RelationshipType::ForeignKey => core_model::PhysicalRelationType::ForeignKey,
            RelationshipType::BelongsTo => core_model::PhysicalRelationType::IndexToTable,
            RelationshipType::FiresOn => core_model::PhysicalRelationType::TriggerToTable,
            RelationshipType::DependsOn => core_model::PhysicalRelationType::DependsOn,
            RelationshipType::PointsTo => core_model::PhysicalRelationType::PointsTo,
        };

        let mut meta = edge.metadata.properties.clone();
        if let Some(ref cname) = edge.metadata.constraint_name {
            meta.insert("constraint_name".to_string(), cname.clone());
        }
        if let Some(ref del) = edge.metadata.delete_rule {
            meta.insert("delete_rule".to_string(), del.clone());
        }
        if edge.metadata.is_external {
            meta.insert("is_external".to_string(), "true".to_string());
        }

        Self {
            source: edge.source.to_key(),
            target: edge.target.to_key(),
            rel_type,
            source_columns: edge.metadata.source_columns.clone(),
            target_columns: edge.metadata.target_columns.clone(),
            metadata: meta,
        }
    }
}

impl From<RelationshipEdge> for core_model::Relationship {
    fn from(edge: RelationshipEdge) -> Self {
        (&edge).into()
    }
}

impl From<&RelationshipEdge> for crate::render::relationship::Relationship {
    fn from(edge: &RelationshipEdge) -> Self {
        Self {
            source_owner: edge.source.owner.clone().unwrap_or_default(),
            source_name: edge.source.name.clone(),
            source_type: edge.source.object_type.display_name().to_string(),
            source_columns: edge.metadata.source_columns.clone(),
            target_owner: edge.target.owner.clone().unwrap_or_default(),
            target_name: edge.target.name.clone(),
            target_type: edge.target.object_type.display_name().to_string(),
            target_columns: edge.metadata.target_columns.clone(),
            relationship_type: edge.rel_type.display_name().to_string(),
            constraint_name: edge.metadata.constraint_name.clone(),
            details: edge.metadata.delete_rule.clone(),
        }
    }
}

// -----------------------------------------------------------------------------
// Graph Node & Status
// -----------------------------------------------------------------------------

/// Identifies whether a graph node is an extracted internal entity or an external reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeStatus {
    /// Discovered and extracted within the local schema metadata.
    Internal,
    /// Referenced by a foreign key, dependency, or synonym but not extracted locally.
    External,
}

/// A node in the schema relationship graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphNode {
    pub object: ObjectRef,
    pub status: NodeStatus,
    pub comment: Option<String>,
    pub properties: BTreeMap<String, String>,
}

impl GraphNode {
    pub fn internal(object: ObjectRef) -> Self {
        Self {
            object,
            status: NodeStatus::Internal,
            comment: None,
            properties: BTreeMap::new(),
        }
    }

    pub fn external(object: ObjectRef) -> Self {
        Self {
            object,
            status: NodeStatus::External,
            comment: None,
            properties: BTreeMap::new(),
        }
    }

    pub fn is_external(&self) -> bool {
        self.status == NodeStatus::External
    }
}

// -----------------------------------------------------------------------------
// Structural Metadata Ingestion Types
// -----------------------------------------------------------------------------

/// Column metadata representation for structural tables and views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ColumnMetadata {
    pub name: String,
    pub data_type: Option<String>,
    pub nullable: Option<bool>,
    pub position: Option<u32>,
    pub comment: Option<String>,
}

/// Constraint type classification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConstraintType {
    PrimaryKey,
    Unique,
    ForeignKey,
    Check,
    Other(String),
}

impl ConstraintType {
    pub fn from_oracle_code(code: &str) -> Self {
        match code.trim().to_ascii_uppercase().as_str() {
            "P" | "PRIMARY KEY" => Self::PrimaryKey,
            "U" | "UNIQUE" => Self::Unique,
            "R" | "FOREIGN KEY" => Self::ForeignKey,
            "C" | "CHECK" => Self::Check,
            other => Self::Other(other.to_string()),
        }
    }
}

/// Oracle constraint metadata ingested from data dictionary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ConstraintMetadata {
    pub name: String,
    pub table_name: String,
    pub table_owner: Option<String>,
    pub constraint_type: Option<ConstraintType>,
    pub columns: Vec<String>,
    pub r_owner: Option<String>,
    pub r_constraint_name: Option<String>,
    pub r_table_name: Option<String>,
    pub r_columns: Vec<String>,
    pub delete_rule: Option<String>,
    pub status: Option<String>,
}

/// Ingested table structural metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TableMetadata {
    pub owner: Option<String>,
    pub name: String,
    pub comment: Option<String>,
    pub columns: Vec<ColumnMetadata>,
    pub constraints: Vec<ConstraintMetadata>,
}

/// Index column specification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexColumn {
    pub name: String,
    pub position: u32,
    pub descend: bool,
}

/// Ingested index structural metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct IndexMetadata {
    pub owner: Option<String>,
    pub name: String,
    pub table_owner: Option<String>,
    pub table_name: String,
    pub index_type: Option<String>,
    pub uniqueness: Option<String>,
    pub columns: Vec<IndexColumn>,
}

/// Ingested trigger structural metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TriggerMetadata {
    pub owner: Option<String>,
    pub name: String,
    pub table_owner: Option<String>,
    pub table_name: String,
    pub base_object_type: Option<ObjectType>,
    pub trigger_type: Option<String>,
    pub triggering_event: Option<String>,
    pub status: Option<String>,
}

/// Oracle dependency metadata entry (e.g. from `ALL_DEPENDENCIES`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyMetadata {
    pub owner: Option<String>,
    pub name: String,
    pub object_type: ObjectType,
    pub referenced_owner: Option<String>,
    pub referenced_name: String,
    pub referenced_type: ObjectType,
    pub referenced_link_name: Option<String>,
}

/// Ingested view structural metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ViewMetadata {
    pub owner: Option<String>,
    pub name: String,
    pub comment: Option<String>,
    pub columns: Vec<ColumnMetadata>,
    pub dependencies: Vec<DependencyMetadata>,
}

/// PL/SQL routine classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutineType {
    Function,
    Procedure,
    Package,
    PackageSpec,
    PackageBody,
}

impl From<RoutineType> for ObjectType {
    fn from(rt: RoutineType) -> Self {
        match rt {
            RoutineType::Function => ObjectType::Function,
            RoutineType::Procedure => ObjectType::Procedure,
            RoutineType::Package => ObjectType::Package,
            RoutineType::PackageSpec => ObjectType::PackageSpec,
            RoutineType::PackageBody => ObjectType::PackageBody,
        }
    }
}

/// Ingested PL/SQL routine structural metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutineMetadata {
    pub owner: Option<String>,
    pub name: String,
    pub routine_type: RoutineType,
    pub comment: Option<String>,
    pub dependencies: Vec<DependencyMetadata>,
}

/// Ingested synonym structural metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SynonymMetadata {
    pub owner: Option<String>,
    pub name: String,
    pub target_owner: Option<String>,
    pub target_name: String,
    pub target_type: Option<ObjectType>,
    pub db_link: Option<String>,
    pub is_public: bool,
}

/// Unified container for structural metadata ingested prior to resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SchemaMetadata {
    pub tables: Vec<TableMetadata>,
    pub constraints: Vec<ConstraintMetadata>,
    pub indexes: Vec<IndexMetadata>,
    pub triggers: Vec<TriggerMetadata>,
    pub views: Vec<ViewMetadata>,
    pub routines: Vec<RoutineMetadata>,
    pub synonyms: Vec<SynonymMetadata>,
    pub dependencies: Vec<DependencyMetadata>,
}

impl SchemaMetadata {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_table(mut self, table: TableMetadata) -> Self {
        self.tables.push(table);
        self
    }

    pub fn with_constraint(mut self, constraint: ConstraintMetadata) -> Self {
        self.constraints.push(constraint);
        self
    }

    pub fn with_index(mut self, index: IndexMetadata) -> Self {
        self.indexes.push(index);
        self
    }

    pub fn with_trigger(mut self, trigger: TriggerMetadata) -> Self {
        self.triggers.push(trigger);
        self
    }

    pub fn with_view(mut self, view: ViewMetadata) -> Self {
        self.views.push(view);
        self
    }

    pub fn with_routine(mut self, routine: RoutineMetadata) -> Self {
        self.routines.push(routine);
        self
    }

    pub fn with_synonym(mut self, synonym: SynonymMetadata) -> Self {
        self.synonyms.push(synonym);
        self
    }

    pub fn with_dependency(mut self, dependency: DependencyMetadata) -> Self {
        self.dependencies.push(dependency);
        self
    }
}

// -----------------------------------------------------------------------------
// Relationship Graph Synthesizer
// -----------------------------------------------------------------------------

/// The physical schema relationship graph.
///
/// Ingests structural metadata, resolves directed dependencies, maintains strict
/// deterministic ordering, and handles external/unresolved references gracefully.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RelationshipGraph {
    /// Internal nodes explicitly ingested from schema metadata.
    internal_nodes: BTreeSet<ObjectRef>,
    /// All graph nodes (internal objects + external target references).
    nodes: BTreeMap<ObjectRef, GraphNode>,
    /// Strictly sorted relationship edges `(source, target, rel_type, metadata)`.
    edges: BTreeSet<RelationshipEdge>,
    /// Raw metadata payload ingested into the graph.
    raw_metadata: SchemaMetadata,
}

impl RelationshipGraph {
    /// Creates an empty relationship graph.
    pub fn new() -> Self {
        Self::default()
    }

    /// Ingests metadata and immediately resolves all physical relationships.
    pub fn from_metadata(metadata: SchemaMetadata) -> Self {
        let mut graph = Self {
            raw_metadata: metadata,
            ..Default::default()
        };
        graph.resolve();
        graph
    }

    /// Alias for `from_metadata`.
    pub fn build(metadata: SchemaMetadata) -> Self {
        Self::from_metadata(metadata)
    }

    /// Builds a `RelationshipGraph` directly from the extracted domain `SchemaModel`.
    pub fn from_schema_model(model: &SchemaModel) -> Self {
        let mut meta = SchemaMetadata::new();

        for (key, table) in &model.tables {
            let mut constraints = Vec::new();
            for c in &table.constraints {
                let ctype = match c.constraint_type {
                    core_model::ConstraintType::PrimaryKey => Some(ConstraintType::PrimaryKey),
                    core_model::ConstraintType::ForeignKey => Some(ConstraintType::ForeignKey),
                    core_model::ConstraintType::Unique => Some(ConstraintType::Unique),
                    core_model::ConstraintType::Check | core_model::ConstraintType::NotNull => {
                        Some(ConstraintType::Check)
                    }
                    core_model::ConstraintType::Other(ref o) => Some(ConstraintType::Other(o.clone())),
                };

                let r_table_name = c.r_table_key.as_ref().map(|k| k.name.clone());
                let r_owner = c
                    .r_table_key
                    .as_ref()
                    .map(|k| k.owner.clone())
                    .or_else(|| c.r_owner.clone());

                constraints.push(ConstraintMetadata {
                    name: c.name.clone(),
                    table_name: key.name.clone(),
                    table_owner: Some(key.owner.clone()),
                    constraint_type: ctype,
                    columns: c.columns.clone(),
                    r_owner,
                    r_constraint_name: c.r_constraint_name.clone(),
                    r_table_name,
                    r_columns: c.r_columns.clone(),
                    delete_rule: c.delete_rule.clone(),
                    status: c.status.clone(),
                });
            }

            meta.tables.push(TableMetadata {
                owner: Some(key.owner.clone()),
                name: key.name.clone(),
                comment: table.comment.clone(),
                columns: table
                    .columns
                    .iter()
                    .map(|col| ColumnMetadata {
                        name: col.name.clone(),
                        data_type: Some(col.data_type.clone()),
                        nullable: Some(col.nullable),
                        position: Some(col.position),
                        comment: col.comment.clone(),
                    })
                    .collect(),
                constraints,
            });
        }

        for (key, view) in &model.views {
            let deps = view
                .dependencies
                .iter()
                .map(|dep| DependencyMetadata {
                    owner: Some(key.owner.clone()),
                    name: key.name.clone(),
                    object_type: ObjectType::View,
                    referenced_owner: Some(dep.owner.clone()),
                    referenced_name: dep.name.clone(),
                    referenced_type: ObjectType::Table,
                    referenced_link_name: None,
                })
                .collect();

            meta.views.push(ViewMetadata {
                owner: Some(key.owner.clone()),
                name: key.name.clone(),
                comment: view.comment.clone(),
                columns: view
                    .columns
                    .iter()
                    .map(|col| ColumnMetadata {
                        name: col.name.clone(),
                        data_type: Some(col.data_type.clone()),
                        nullable: Some(col.nullable),
                        position: Some(col.position),
                        comment: col.comment.clone(),
                    })
                    .collect(),
                dependencies: deps,
            });
        }

        for (key, routine) in &model.routines {
            let rtype = if routine.is_function() {
                RoutineType::Function
            } else {
                RoutineType::Procedure
            };
            let deps = routine
                .dependencies
                .iter()
                .map(|dep| DependencyMetadata {
                    owner: Some(key.owner.clone()),
                    name: key.name.clone(),
                    object_type: rtype.into(),
                    referenced_owner: Some(dep.owner.clone()),
                    referenced_name: dep.name.clone(),
                    referenced_type: ObjectType::Table,
                    referenced_link_name: None,
                })
                .collect();

            meta.routines.push(RoutineMetadata {
                owner: Some(key.owner.clone()),
                name: key.name.clone(),
                routine_type: rtype,
                comment: routine.comment.clone(),
                dependencies: deps,
            });
        }

        for (key, pkg) in &model.packages {
            let deps = pkg
                .dependencies
                .iter()
                .map(|dep| DependencyMetadata {
                    owner: Some(key.owner.clone()),
                    name: key.name.clone(),
                    object_type: ObjectType::Package,
                    referenced_owner: Some(dep.owner.clone()),
                    referenced_name: dep.name.clone(),
                    referenced_type: ObjectType::Table,
                    referenced_link_name: None,
                })
                .collect();

            meta.routines.push(RoutineMetadata {
                owner: Some(key.owner.clone()),
                name: key.name.clone(),
                routine_type: RoutineType::Package,
                comment: pkg.comment.clone(),
                dependencies: deps,
            });
        }

        for (key, idx) in &model.indexes {
            meta.indexes.push(IndexMetadata {
                owner: Some(key.owner.clone()),
                name: key.name.clone(),
                table_owner: Some(idx.table_key.owner.clone()),
                table_name: idx.table_key.name.clone(),
                index_type: Some(idx.index_type.clone()),
                uniqueness: Some(if idx.is_unique { "UNIQUE" } else { "NONUNIQUE" }.to_string()),
                columns: idx
                    .columns
                    .iter()
                    .map(|c| IndexColumn {
                        name: c.name.clone(),
                        position: c.position,
                        descend: c.descend.eq_ignore_ascii_case("DESC"),
                    })
                    .collect(),
            });
        }

        for (key, trg) in &model.triggers {
            let (target_owner, target_name) = match &trg.base_object {
                Some(base) => (Some(base.owner.clone()), base.name.clone()),
                None => (Some(key.owner.clone()), "UNKNOWN".to_string()),
            };
            meta.triggers.push(TriggerMetadata {
                owner: Some(key.owner.clone()),
                name: key.name.clone(),
                table_owner: target_owner,
                table_name: target_name,
                base_object_type: Some(ObjectType::Table),
                trigger_type: Some(trg.trigger_type.clone()),
                triggering_event: Some(trg.triggering_event.clone()),
                status: trg.status.clone(),
            });
        }

        for (key, syn) in &model.synonyms {
            meta.synonyms.push(SynonymMetadata {
                owner: Some(key.owner.clone()),
                name: key.name.clone(),
                target_owner: Some(syn.target.owner.clone()),
                target_name: syn.target.name.clone(),
                target_type: Some(ObjectType::Table),
                db_link: syn.db_link.clone(),
                is_public: syn.is_public,
            });
        }

        Self::from_metadata(meta)
    }

    /// Resolves physical relationships and updates the domain `SchemaModel` in-place.
    ///
    /// Populates `model.relationships`, `table.indexes`, `table.triggers`,
    /// `table.dependencies`, and `table.referenced_by`.
    pub fn resolve_model(model: &mut SchemaModel) -> Self {
        let graph = Self::from_schema_model(model);

        model.relationships.clear();
        for edge in graph.edges() {
            model.relationships.insert(edge.into());

            let src_key = edge.source.to_key();
            let tgt_key = edge.target.to_key();

            match edge.rel_type {
                RelationshipType::ForeignKey => {
                    if let Some(src_tab) = model.tables.get_mut(&src_key) {
                        src_tab.dependencies.insert(tgt_key.clone());
                    }
                    if let Some(tgt_tab) = model.tables.get_mut(&tgt_key) {
                        tgt_tab.referenced_by.insert(src_key);
                    }
                }
                RelationshipType::BelongsTo => {
                    if let Some(table) = model.tables.get_mut(&tgt_key) {
                        table.indexes.insert(src_key);
                    }
                }
                RelationshipType::FiresOn => {
                    if let Some(table) = model.tables.get_mut(&tgt_key) {
                        table.triggers.insert(src_key);
                    }
                }
                RelationshipType::DependsOn => {
                    if let Some(view) = model.views.get_mut(&src_key) {
                        view.dependencies.insert(tgt_key.clone());
                    }
                    if let Some(tab) = model.tables.get_mut(&tgt_key) {
                        tab.referenced_by.insert(src_key);
                    }
                }
                RelationshipType::PointsTo => {}
            }
        }

        graph
    }

    // --- Ingestion API ---

    pub fn add_table(&mut self, table: TableMetadata) {
        self.raw_metadata.tables.push(table);
    }

    pub fn add_constraint(&mut self, constraint: ConstraintMetadata) {
        self.raw_metadata.constraints.push(constraint);
    }

    pub fn add_index(&mut self, index: IndexMetadata) {
        self.raw_metadata.indexes.push(index);
    }

    pub fn add_trigger(&mut self, trigger: TriggerMetadata) {
        self.raw_metadata.triggers.push(trigger);
    }

    pub fn add_view(&mut self, view: ViewMetadata) {
        self.raw_metadata.views.push(view);
    }

    pub fn add_routine(&mut self, routine: RoutineMetadata) {
        self.raw_metadata.routines.push(routine);
    }

    pub fn add_synonym(&mut self, synonym: SynonymMetadata) {
        self.raw_metadata.synonyms.push(synonym);
    }

    pub fn add_dependency(&mut self, dependency: DependencyMetadata) {
        self.raw_metadata.dependencies.push(dependency);
    }

    pub fn ingest_metadata(&mut self, metadata: SchemaMetadata) {
        self.raw_metadata.tables.extend(metadata.tables);
        self.raw_metadata.constraints.extend(metadata.constraints);
        self.raw_metadata.indexes.extend(metadata.indexes);
        self.raw_metadata.triggers.extend(metadata.triggers);
        self.raw_metadata.views.extend(metadata.views);
        self.raw_metadata.routines.extend(metadata.routines);
        self.raw_metadata.synonyms.extend(metadata.synonyms);
        self.raw_metadata.dependencies.extend(metadata.dependencies);
    }

    // --- Resolution Algorithm ---

    /// Resolves all directed physical database relationships.
    ///
    /// Implements:
    /// - Table -> Table (Foreign Keys)
    /// - Index -> Table (`belongs_to`)
    /// - Trigger -> Table (`fires_on`)
    /// - View/Routine/Package -> Table/View (`depends_on`)
    /// - Synonym -> Target (`points_to`)
    ///
    /// Edges are stored in a `BTreeSet` with deterministic ordering `(source, target, rel_type)`.
    /// Missing or external target references are marked as `NodeStatus::External` without crashing.
    pub fn resolve(&mut self) {
        self.internal_nodes.clear();
        self.nodes.clear();
        self.edges.clear();

        // 1. Register all internal nodes from raw metadata
        for table in &self.raw_metadata.tables {
            let obj = ObjectRef::table(table.owner.clone(), table.name.clone());
            self.internal_nodes.insert(obj.clone());
            let mut node = GraphNode::internal(obj.clone());
            node.comment = table.comment.clone();
            node.properties
                .insert("columns_count".to_string(), table.columns.len().to_string());
            self.nodes.insert(obj, node);
        }

        for view in &self.raw_metadata.views {
            let obj = ObjectRef::view(view.owner.clone(), view.name.clone());
            self.internal_nodes.insert(obj.clone());
            let mut node = GraphNode::internal(obj.clone());
            node.comment = view.comment.clone();
            node.properties
                .insert("columns_count".to_string(), view.columns.len().to_string());
            self.nodes.insert(obj, node);
        }

        for routine in &self.raw_metadata.routines {
            let obj = ObjectRef::new(
                routine.owner.clone(),
                routine.name.clone(),
                routine.routine_type.into(),
            );
            self.internal_nodes.insert(obj.clone());
            let mut node = GraphNode::internal(obj.clone());
            node.comment = routine.comment.clone();
            self.nodes.insert(obj, node);
        }

        for index in &self.raw_metadata.indexes {
            let obj = ObjectRef::index(index.owner.clone(), index.name.clone());
            self.internal_nodes.insert(obj.clone());
            let mut node = GraphNode::internal(obj.clone());
            if let Some(ref itype) = index.index_type {
                node.properties.insert("index_type".to_string(), itype.clone());
            }
            if let Some(ref u) = index.uniqueness {
                node.properties.insert("uniqueness".to_string(), u.clone());
            }
            self.nodes.insert(obj, node);
        }

        for trigger in &self.raw_metadata.triggers {
            let obj = ObjectRef::trigger(trigger.owner.clone(), trigger.name.clone());
            self.internal_nodes.insert(obj.clone());
            let mut node = GraphNode::internal(obj.clone());
            if let Some(ref status) = trigger.status {
                node.properties.insert("status".to_string(), status.clone());
            }
            self.nodes.insert(obj, node);
        }

        for synonym in &self.raw_metadata.synonyms {
            let obj = ObjectRef::synonym(synonym.owner.clone(), synonym.name.clone());
            self.internal_nodes.insert(obj.clone());
            let mut node = GraphNode::internal(obj.clone());
            node.properties
                .insert("is_public".to_string(), synonym.is_public.to_string());
            if let Some(ref dblink) = synonym.db_link {
                node.properties.insert("db_link".to_string(), dblink.clone());
            }
            self.nodes.insert(obj, node);
        }

        // 2. Build index of Primary Key & Unique constraints for foreign key target resolution
        let mut pk_uk_index: PkUkIndex = BTreeMap::new();
        let mut pk_uk_by_name: BTreeMap<String, PkUkEntry> = BTreeMap::new();

        let mut register_pk_uk = |c: &ConstraintMetadata| {
            if let Some(ref ctype) = c.constraint_type
                && matches!(ctype, ConstraintType::PrimaryKey | ConstraintType::Unique)
            {
                let owner_up = c.table_owner.as_deref().map(str::to_ascii_uppercase);
                let name_up = c.name.to_ascii_uppercase();
                let val = (c.table_owner.clone(), c.table_name.clone(), c.columns.clone());
                pk_uk_index.insert((owner_up, name_up.clone()), val.clone());
                pk_uk_by_name.insert(name_up, val);
            }
        };

        for c in &self.raw_metadata.constraints {
            register_pk_uk(c);
        }
        for table in &self.raw_metadata.tables {
            for c in &table.constraints {
                register_pk_uk(c);
            }
        }

        // 3. Resolve Table -> Table (Foreign Keys)
        let mut resolve_foreign_key = |fk: &ConstraintMetadata| {
            if fk.constraint_type.as_ref() != Some(&ConstraintType::ForeignKey) {
                return;
            }

            let source = ObjectRef::table(fk.table_owner.clone(), fk.table_name.clone());

            // Target table resolution strategy
            let (target_table_name, target_owner, mut target_cols) = if let Some(ref r_tname) =
                fk.r_table_name
            {
                let owner = fk.r_owner.clone().or_else(|| fk.table_owner.clone());
                (r_tname.clone(), owner, fk.r_columns.clone())
            } else if let Some(ref r_cname) = fk.r_constraint_name {
                let owner_up = fk.r_owner.as_deref().map(str::to_ascii_uppercase);
                let name_up = r_cname.to_ascii_uppercase();

                if let Some((t_owner, t_name, cols)) = pk_uk_index.get(&(owner_up, name_up.clone())) {
                    (
                        t_name.clone(),
                        t_owner.clone(),
                        if fk.r_columns.is_empty() {
                            cols.clone()
                        } else {
                            fk.r_columns.clone()
                        },
                    )
                } else if let Some((t_owner, t_name, cols)) = pk_uk_by_name.get(&name_up) {
                    (
                        t_name.clone(),
                        t_owner.clone(),
                        if fk.r_columns.is_empty() {
                            cols.clone()
                        } else {
                            fk.r_columns.clone()
                        },
                    )
                } else {
                    debug!(
                        "Foreign key constraint target PK '{}' not found in metadata; marking as external",
                        r_cname
                    );
                    (r_cname.clone(), fk.r_owner.clone(), fk.r_columns.clone())
                }
            } else {
                warn!(
                    "Foreign key '{}' lacks both r_table_name and r_constraint_name; skipping",
                    fk.name
                );
                return;
            };

            let target = ObjectRef::table(target_owner, target_table_name);
            let is_external = !self.internal_nodes.contains(&target);

            if is_external {
                self.nodes
                    .entry(target.clone())
                    .or_insert_with(|| GraphNode::external(target.clone()));
            }

            // Lookup PK columns from internal table if not yet resolved
            if target_cols.is_empty()
                && let Some(target_table) = self.raw_metadata.tables.iter().find(|t| {
                    t.name.eq_ignore_ascii_case(&target.name)
                        && match (&t.owner, &target.owner) {
                            (Some(o1), Some(o2)) => o1.eq_ignore_ascii_case(o2),
                            _ => true,
                        }
                })
                && let Some(pk) = target_table
                    .constraints
                    .iter()
                    .find(|c| c.constraint_type == Some(ConstraintType::PrimaryKey))
            {
                target_cols = pk.columns.clone();
            }

            let mut meta = RelationshipMetadata {
                constraint_name: Some(fk.name.clone()),
                source_columns: fk.columns.clone(),
                target_columns: target_cols,
                delete_rule: fk.delete_rule.clone(),
                is_external,
                properties: BTreeMap::new(),
            };
            if let Some(ref status) = fk.status {
                meta.properties.insert("status".to_string(), status.clone());
            }

            self.edges.insert(RelationshipEdge::new(
                source,
                target,
                RelationshipType::ForeignKey,
                meta,
            ));
        };

        for c in &self.raw_metadata.constraints {
            resolve_foreign_key(c);
        }
        for table in &self.raw_metadata.tables {
            for c in &table.constraints {
                resolve_foreign_key(c);
            }
        }

        // 4. Resolve Index -> Table (`belongs_to`)
        for idx in &self.raw_metadata.indexes {
            let source = ObjectRef::index(idx.owner.clone(), idx.name.clone());
            let target_owner = idx.table_owner.clone().or_else(|| idx.owner.clone());
            let target = ObjectRef::table(target_owner, idx.table_name.clone());
            let is_external = !self.internal_nodes.contains(&target);

            if is_external {
                self.nodes
                    .entry(target.clone())
                    .or_insert_with(|| GraphNode::external(target.clone()));
            }

            let source_cols = idx.columns.iter().map(|c| c.name.clone()).collect();
            let mut props = BTreeMap::new();
            if let Some(ref itype) = idx.index_type {
                props.insert("index_type".to_string(), itype.clone());
            }
            if let Some(ref u) = idx.uniqueness {
                props.insert("uniqueness".to_string(), u.clone());
            }

            let meta = RelationshipMetadata {
                constraint_name: None,
                source_columns: source_cols,
                target_columns: Vec::new(),
                delete_rule: None,
                is_external,
                properties: props,
            };

            self.edges.insert(RelationshipEdge::new(
                source,
                target,
                RelationshipType::BelongsTo,
                meta,
            ));
        }

        // 5. Resolve Trigger -> Table (`fires_on`)
        for trg in &self.raw_metadata.triggers {
            let source = ObjectRef::trigger(trg.owner.clone(), trg.name.clone());
            let base_type = trg.base_object_type.unwrap_or(ObjectType::Table);
            let target_owner = trg.table_owner.clone().or_else(|| trg.owner.clone());
            let target = ObjectRef::new(target_owner, trg.table_name.clone(), base_type);
            let is_external = !self.internal_nodes.contains(&target);

            if is_external {
                self.nodes
                    .entry(target.clone())
                    .or_insert_with(|| GraphNode::external(target.clone()));
            }

            let mut props = BTreeMap::new();
            if let Some(ref tevent) = trg.triggering_event {
                props.insert("triggering_event".to_string(), tevent.clone());
            }
            if let Some(ref ttype) = trg.trigger_type {
                props.insert("trigger_type".to_string(), ttype.clone());
            }
            if let Some(ref status) = trg.status {
                props.insert("status".to_string(), status.clone());
            }

            let meta = RelationshipMetadata {
                constraint_name: None,
                source_columns: Vec::new(),
                target_columns: Vec::new(),
                delete_rule: None,
                is_external,
                properties: props,
            };

            self.edges.insert(RelationshipEdge::new(
                source,
                target,
                RelationshipType::FiresOn,
                meta,
            ));
        }

        // 6. Resolve View/Routine/Package -> Table/View (`depends_on`)
        let mut resolve_dependency = |dep: &DependencyMetadata| {
            let source = ObjectRef::new(dep.owner.clone(), dep.name.clone(), dep.object_type);
            let target = ObjectRef::new(
                dep.referenced_owner.clone(),
                dep.referenced_name.clone(),
                dep.referenced_type,
            );

            let is_external =
                dep.referenced_link_name.is_some() || !self.internal_nodes.contains(&target);

            if is_external {
                self.nodes
                    .entry(target.clone())
                    .or_insert_with(|| GraphNode::external(target.clone()));
            }

            let mut props = BTreeMap::new();
            if let Some(ref link) = dep.referenced_link_name {
                props.insert("db_link".to_string(), link.clone());
            }

            let meta = RelationshipMetadata {
                constraint_name: None,
                source_columns: Vec::new(),
                target_columns: Vec::new(),
                delete_rule: None,
                is_external,
                properties: props,
            };

            self.edges.insert(RelationshipEdge::new(
                source,
                target,
                RelationshipType::DependsOn,
                meta,
            ));
        };

        for view in &self.raw_metadata.views {
            for dep in &view.dependencies {
                resolve_dependency(dep);
            }
        }
        for routine in &self.raw_metadata.routines {
            for dep in &routine.dependencies {
                resolve_dependency(dep);
            }
        }
        for dep in &self.raw_metadata.dependencies {
            resolve_dependency(dep);
        }

        // 7. Resolve Synonym -> Target (`points_to`)
        for syn in &self.raw_metadata.synonyms {
            let source = ObjectRef::synonym(syn.owner.clone(), syn.name.clone());

            let target_type = syn.target_type.unwrap_or(ObjectType::Table);
            let target = ObjectRef::new(
                syn.target_owner.clone(),
                syn.target_name.clone(),
                target_type,
            );

            let is_external =
                syn.db_link.is_some() || !self.internal_nodes.contains(&target);

            if is_external {
                self.nodes
                    .entry(target.clone())
                    .or_insert_with(|| GraphNode::external(target.clone()));
            }

            let mut props = BTreeMap::new();
            props.insert("is_public".to_string(), syn.is_public.to_string());
            if let Some(ref dblink) = syn.db_link {
                props.insert("db_link".to_string(), dblink.clone());
            }

            let meta = RelationshipMetadata {
                constraint_name: None,
                source_columns: Vec::new(),
                target_columns: Vec::new(),
                delete_rule: None,
                is_external,
                properties: props,
            };

            self.edges.insert(RelationshipEdge::new(
                source,
                target,
                RelationshipType::PointsTo,
                meta,
            ));
        }
    }

    // --- Query and Navigation API ---

    /// Returns an iterator over all resolved directed edges in deterministic order.
    pub fn edges(&self) -> impl Iterator<Item = &RelationshipEdge> {
        self.edges.iter()
    }

    /// Total count of directed edges.
    pub fn edge_count(&self) -> usize {
        self.edges.len()
    }

    /// Returns an iterator over all graph nodes (internal + external) in deterministic order.
    pub fn nodes(&self) -> impl Iterator<Item = &GraphNode> {
        self.nodes.values()
    }

    /// Total count of graph nodes.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Finds a node by object reference.
    pub fn get_node(&self, obj: &ObjectRef) -> Option<&GraphNode> {
        self.nodes.get(obj).or_else(|| {
            self.nodes
                .iter()
                .find(|(k, _)| k.matches_loosely(obj))
                .map(|(_, v)| v)
        })
    }

    /// Checks if a node exists in the graph.
    pub fn contains_node(&self, obj: &ObjectRef) -> bool {
        self.get_node(obj).is_some()
    }

    /// Checks if an object is external to the extracted schema.
    pub fn is_external(&self, obj: &ObjectRef) -> bool {
        self.get_node(obj).is_none_or(|n| n.is_external())
    }

    /// Returns all internal nodes.
    pub fn internal_nodes(&self) -> Vec<&GraphNode> {
        self.nodes.values().filter(|n| !n.is_external()).collect()
    }

    /// Returns all external reference nodes.
    pub fn external_nodes(&self) -> Vec<&GraphNode> {
        self.nodes.values().filter(|n| n.is_external()).collect()
    }

    /// Outgoing edges originating from the specified source object.
    pub fn outgoing_edges(&self, source: &ObjectRef) -> Vec<&RelationshipEdge> {
        self.edges
            .iter()
            .filter(|e| e.source == *source || e.source.matches_loosely(source))
            .collect()
    }

    /// Incoming edges targeting the specified target object.
    pub fn incoming_edges(&self, target: &ObjectRef) -> Vec<&RelationshipEdge> {
        self.edges
            .iter()
            .filter(|e| e.target == *target || e.target.matches_loosely(target))
            .collect()
    }

    /// All relationships involving the specified object (both incoming and outgoing).
    pub fn relationships_for_object(&self, obj: &ObjectRef) -> Vec<&RelationshipEdge> {
        self.edges
            .iter()
            .filter(|e| {
                e.source == *obj
                    || e.target == *obj
                    || e.source.matches_loosely(obj)
                    || e.target.matches_loosely(obj)
            })
            .collect()
    }

    /// Outgoing foreign keys originating from a table.
    pub fn foreign_keys_from(&self, table: &ObjectRef) -> Vec<&RelationshipEdge> {
        self.outgoing_edges(table)
            .into_iter()
            .filter(|e| e.rel_type == RelationshipType::ForeignKey)
            .collect()
    }

    /// Incoming foreign keys referencing a table.
    pub fn foreign_keys_to(&self, table: &ObjectRef) -> Vec<&RelationshipEdge> {
        self.incoming_edges(table)
            .into_iter()
            .filter(|e| e.rel_type == RelationshipType::ForeignKey)
            .collect()
    }

    /// Indexes belonging to the specified table.
    pub fn indexes_for_table(&self, table: &ObjectRef) -> Vec<&RelationshipEdge> {
        self.incoming_edges(table)
            .into_iter()
            .filter(|e| e.rel_type == RelationshipType::BelongsTo)
            .collect()
    }

    /// Triggers firing on the specified table/view.
    pub fn triggers_for_table(&self, table: &ObjectRef) -> Vec<&RelationshipEdge> {
        self.incoming_edges(table)
            .into_iter()
            .filter(|e| e.rel_type == RelationshipType::FiresOn)
            .collect()
    }

    /// Synonyms pointing to the specified target object.
    pub fn synonyms_for_target(&self, target: &ObjectRef) -> Vec<&RelationshipEdge> {
        self.incoming_edges(target)
            .into_iter()
            .filter(|e| e.rel_type == RelationshipType::PointsTo)
            .collect()
    }

    /// Directly referenced objects that the given source depends upon.
    pub fn dependencies_of(&self, source: &ObjectRef) -> Vec<&ObjectRef> {
        self.outgoing_edges(source)
            .into_iter()
            .map(|e| &e.target)
            .collect()
    }

    /// Directly dependent objects that depend upon the given target.
    pub fn dependents_of(&self, target: &ObjectRef) -> Vec<&ObjectRef> {
        self.incoming_edges(target)
            .into_iter()
            .map(|e| &e.source)
            .collect()
    }

    /// Computes the set of transitive dependencies (closure) reachable from a source object.
    pub fn transitive_dependencies(&self, source: &ObjectRef) -> BTreeSet<ObjectRef> {
        let mut visited = BTreeSet::new();
        let mut queue = VecDeque::new();
        queue.push_back(source.clone());

        while let Some(current) = queue.pop_front() {
            for edge in self.outgoing_edges(&current) {
                if visited.insert(edge.target.clone()) {
                    queue.push_back(edge.target.clone());
                }
            }
        }

        visited
    }

    /// Detects directed cycles in the physical graph (e.g. mutual foreign keys).
    pub fn find_cycles(&self) -> Vec<Vec<ObjectRef>> {
        let mut cycles = Vec::new();
        let mut visited = BTreeSet::new();
        let mut rec_stack = BTreeSet::new();
        let mut path = Vec::new();

        fn dfs(
            node: &ObjectRef,
            graph: &RelationshipGraph,
            visited: &mut BTreeSet<ObjectRef>,
            rec_stack: &mut BTreeSet<ObjectRef>,
            path: &mut Vec<ObjectRef>,
            cycles: &mut Vec<Vec<ObjectRef>>,
        ) {
            visited.insert(node.clone());
            rec_stack.insert(node.clone());
            path.push(node.clone());

            for edge in graph.outgoing_edges(node) {
                if !visited.contains(&edge.target) {
                    dfs(&edge.target, graph, visited, rec_stack, path, cycles);
                } else if rec_stack.contains(&edge.target)
                    && let Some(idx) = path.iter().position(|x| x == &edge.target)
                {
                    let mut cycle = path[idx..].to_vec();
                    cycle.push(edge.target.clone());
                    cycles.push(cycle);
                }
            }

            path.pop();
            rec_stack.remove(node);
        }

        for node in self.nodes.keys() {
            if !visited.contains(node) {
                dfs(
                    node,
                    self,
                    &mut visited,
                    &mut rec_stack,
                    &mut path,
                    &mut cycles,
                );
            }
        }

        cycles
    }

    /// Topologically sorts nodes in dependency order (referenced objects first).
    ///
    /// If cycles are detected, returns an error containing the remaining cyclic nodes.
    pub fn topological_sort(&self) -> Result<Vec<ObjectRef>, Vec<ObjectRef>> {
        let mut in_degree: BTreeMap<ObjectRef, usize> = BTreeMap::new();
        for node in self.nodes.keys() {
            in_degree.insert(node.clone(), 0);
        }

        for edge in &self.edges {
            *in_degree.entry(edge.source.clone()).or_insert(0) += 1;
        }

        let mut queue = VecDeque::new();
        for (node, &degree) in &in_degree {
            if degree == 0 {
                queue.push_back(node.clone());
            }
        }

        let mut sorted = Vec::new();
        while let Some(node) = queue.pop_front() {
            sorted.push(node.clone());
            for edge in self.incoming_edges(&node) {
                if let Some(deg) = in_degree.get_mut(&edge.source) {
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push_back(edge.source.clone());
                    }
                }
            }
        }

        if sorted.len() == self.nodes.len() {
            Ok(sorted)
        } else {
            let unresolved: Vec<ObjectRef> = in_degree
                .into_iter()
                .filter(|(_, deg)| *deg > 0)
                .map(|(node, _)| node)
                .collect();
            Err(unresolved)
        }
    }

    /// Returns nodes with no incoming or outgoing relationships.
    pub fn isolated_nodes(&self) -> Vec<&GraphNode> {
        self.nodes
            .values()
            .filter(|n| {
                self.outgoing_edges(&n.object).is_empty()
                    && self.incoming_edges(&n.object).is_empty()
            })
            .collect()
    }

    // --- Diagram & Export Generation ---

    /// Generates a Mermaid relationship graph diagram (FRD.md §22).
    pub fn to_mermaid(&self) -> String {
        let mut out = String::new();
        out.push_str("graph TD\n");

        // Group nodes by object type in deterministic order
        let mut by_type: BTreeMap<ObjectType, Vec<&GraphNode>> = BTreeMap::new();
        for node in self.nodes.values() {
            by_type.entry(node.object.object_type).or_default().push(node);
        }

        for (otype, nodes) in by_type {
            let sub_title = format!("{}s", otype.display_name());
            out.push_str(&format!("    subgraph \"{}\"\n", sub_title));
            for n in nodes {
                let id = sanitize_mermaid_id(&n.object.canonical_id());
                let label = if n.is_external() {
                    format!(
                        "{}: {} (external)",
                        n.object.object_type.display_name(),
                        n.object.canonical_id()
                    )
                } else {
                    format!(
                        "{}: {}",
                        n.object.object_type.display_name(),
                        n.object.canonical_id()
                    )
                };
                out.push_str(&format!("        {}[\"{}\"]\n", id, label));
            }
            out.push_str("    end\n");
        }

        for edge in &self.edges {
            let src_id = sanitize_mermaid_id(&edge.source.canonical_id());
            let tgt_id = sanitize_mermaid_id(&edge.target.canonical_id());
            let label = if let Some(ref cname) = edge.metadata.constraint_name {
                format!("{} ({})", edge.rel_type.display_name(), cname)
            } else {
                edge.rel_type.display_name().to_string()
            };
            out.push_str(&format!("    {} -->|\"{}\"| {}\n", src_id, label, tgt_id));
        }

        out
    }

    /// Generates a Graphviz DOT diagram (FRD.md §22).
    pub fn to_dot(&self) -> String {
        let mut out = String::new();
        out.push_str("digraph SchemaRelationships {\n");
        out.push_str("    rankdir=LR;\n");
        out.push_str("    node [shape=box, fontname=\"Helvetica\"];\n");
        out.push_str("    edge [fontname=\"Helvetica\", fontsize=10];\n\n");

        for node in self.nodes.values() {
            let style = if node.is_external() {
                " [style=dashed, color=gray]"
            } else {
                ""
            };
            out.push_str(&format!("    \"{}\"{};\n", node.object.canonical_id(), style));
        }
        out.push('\n');

        for edge in &self.edges {
            let label = if let Some(ref cname) = edge.metadata.constraint_name {
                format!("{}: {}", edge.rel_type.as_str(), cname)
            } else {
                edge.rel_type.as_str().to_string()
            };
            out.push_str(&format!(
                "    \"{}\" -> \"{}\" [label=\"{}\"];\n",
                edge.source.canonical_id(),
                edge.target.canonical_id(),
                label
            ));
        }

        out.push_str("}\n");
        out
    }

    /// Renders an atomic relationship document for an edge.
    pub fn render_relationship_markdown(&self, edge: &RelationshipEdge) -> String {
        edge.to_markdown()
    }
}

fn sanitize_mermaid_id(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

// -----------------------------------------------------------------------------
// Unit Tests
// -----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_foreign_key_resolution_same_schema() {
        let mut meta = SchemaMetadata::new();
        meta = meta
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "PRODUCTS".to_string(),
                comment: Some("Products master".to_string()),
                columns: vec![ColumnMetadata {
                    name: "PRODUCT_CODE".to_string(),
                    data_type: Some("NUMBER".to_string()),
                    nullable: Some(false),
                    position: Some(1),
                    comment: None,
                }],
                constraints: vec![ConstraintMetadata {
                    name: "PK_PRODUCTS".to_string(),
                    table_name: "PRODUCTS".to_string(),
                    table_owner: Some("ERP".to_string()),
                    constraint_type: Some(ConstraintType::PrimaryKey),
                    columns: vec!["PRODUCT_CODE".to_string()],
                    ..Default::default()
                }],
            })
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "INVENTORY_LEDGER".to_string(),
                comment: Some("Stock movements".to_string()),
                columns: vec![
                    ColumnMetadata {
                        name: "ID".to_string(),
                        data_type: Some("NUMBER".to_string()),
                        nullable: Some(false),
                        position: Some(1),
                        comment: None,
                    },
                    ColumnMetadata {
                        name: "PRODUCT_CODE".to_string(),
                        data_type: Some("NUMBER".to_string()),
                        nullable: Some(false),
                        position: Some(2),
                        comment: None,
                    },
                ],
                constraints: vec![ConstraintMetadata {
                    name: "FK_LEDGER_PRODUCT".to_string(),
                    table_name: "INVENTORY_LEDGER".to_string(),
                    table_owner: Some("ERP".to_string()),
                    constraint_type: Some(ConstraintType::ForeignKey),
                    columns: vec!["PRODUCT_CODE".to_string()],
                    r_owner: Some("ERP".to_string()),
                    r_table_name: Some("PRODUCTS".to_string()),
                    r_columns: vec!["PRODUCT_CODE".to_string()],
                    delete_rule: Some("CASCADE".to_string()),
                    status: Some("ENABLED".to_string()),
                    ..Default::default()
                }],
            });

        let graph = RelationshipGraph::build(meta);
        assert_eq!(graph.edge_count(), 1);

        let edge = graph.edges().next().unwrap();
        assert_eq!(edge.source, ObjectRef::table(Some("ERP"), "INVENTORY_LEDGER"));
        assert_eq!(edge.target, ObjectRef::table(Some("ERP"), "PRODUCTS"));
        assert_eq!(edge.rel_type, RelationshipType::ForeignKey);
        assert_eq!(
            edge.metadata.constraint_name.as_deref(),
            Some("FK_LEDGER_PRODUCT")
        );
        assert_eq!(edge.metadata.source_columns, vec!["PRODUCT_CODE"]);
        assert_eq!(edge.metadata.target_columns, vec!["PRODUCT_CODE"]);
        assert_eq!(edge.metadata.delete_rule.as_deref(), Some("CASCADE"));
        assert!(!edge.metadata.is_external);
    }

    #[test]
    fn test_foreign_key_with_pk_lookup() {
        // FK specifies r_constraint_name without r_table_name
        let mut meta = SchemaMetadata::new();
        meta = meta
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "CUSTOMERS".to_string(),
                constraints: vec![ConstraintMetadata {
                    name: "PK_CUSTOMERS".to_string(),
                    table_name: "CUSTOMERS".to_string(),
                    table_owner: Some("ERP".to_string()),
                    constraint_type: Some(ConstraintType::PrimaryKey),
                    columns: vec!["CUST_ID".to_string()],
                    ..Default::default()
                }],
                ..Default::default()
            })
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "ORDERS".to_string(),
                constraints: vec![ConstraintMetadata {
                    name: "FK_ORDERS_CUST".to_string(),
                    table_name: "ORDERS".to_string(),
                    table_owner: Some("ERP".to_string()),
                    constraint_type: Some(ConstraintType::ForeignKey),
                    columns: vec!["CUSTOMER_ID".to_string()],
                    r_owner: Some("ERP".to_string()),
                    r_constraint_name: Some("PK_CUSTOMERS".to_string()),
                    r_table_name: None,
                    r_columns: Vec::new(),
                    ..Default::default()
                }],
                ..Default::default()
            });

        let graph = RelationshipGraph::build(meta);
        assert_eq!(graph.edge_count(), 1);

        let edge = graph.edges().next().unwrap();
        assert_eq!(edge.source.name, "ORDERS");
        assert_eq!(edge.target.name, "CUSTOMERS");
        assert_eq!(edge.metadata.source_columns, vec!["CUSTOMER_ID"]);
        assert_eq!(edge.metadata.target_columns, vec!["CUST_ID"]);
    }

    #[test]
    fn test_composite_foreign_key() {
        let mut meta = SchemaMetadata::new();
        meta = meta
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "ORDERS".to_string(),
                constraints: vec![ConstraintMetadata {
                    name: "PK_ORDERS".to_string(),
                    table_name: "ORDERS".to_string(),
                    table_owner: Some("ERP".to_string()),
                    constraint_type: Some(ConstraintType::PrimaryKey),
                    columns: vec!["TENANT_ID".to_string(), "ORDER_ID".to_string()],
                    ..Default::default()
                }],
                ..Default::default()
            })
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "ORDER_ITEMS".to_string(),
                constraints: vec![ConstraintMetadata {
                    name: "FK_ITEMS_ORDERS".to_string(),
                    table_name: "ORDER_ITEMS".to_string(),
                    table_owner: Some("ERP".to_string()),
                    constraint_type: Some(ConstraintType::ForeignKey),
                    columns: vec!["TENANT_ID".to_string(), "ORDER_ID".to_string()],
                    r_owner: Some("ERP".to_string()),
                    r_table_name: Some("ORDERS".to_string()),
                    r_columns: vec!["TENANT_ID".to_string(), "ORDER_ID".to_string()],
                    ..Default::default()
                }],
                ..Default::default()
            });

        let graph = RelationshipGraph::build(meta);
        let edge = graph.edges().next().unwrap();
        assert_eq!(edge.metadata.source_columns, vec!["TENANT_ID", "ORDER_ID"]);
        assert_eq!(edge.metadata.target_columns, vec!["TENANT_ID", "ORDER_ID"]);
    }

    #[test]
    fn test_index_belongs_to_resolution() {
        let mut meta = SchemaMetadata::new();
        meta = meta
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "USERS".to_string(),
                ..Default::default()
            })
            .with_index(IndexMetadata {
                owner: Some("ERP".to_string()),
                name: "IDX_USERS_EMAIL".to_string(),
                table_owner: Some("ERP".to_string()),
                table_name: "USERS".to_string(),
                index_type: Some("NORMAL".to_string()),
                uniqueness: Some("UNIQUE".to_string()),
                columns: vec![IndexColumn {
                    name: "EMAIL".to_string(),
                    position: 1,
                    descend: false,
                }],
            });

        let graph = RelationshipGraph::build(meta);
        let fks = graph.indexes_for_table(&ObjectRef::table(Some("ERP"), "USERS"));
        assert_eq!(fks.len(), 1);
        let edge = fks[0];
        assert_eq!(
            edge.source,
            ObjectRef::index(Some("ERP"), "IDX_USERS_EMAIL")
        );
        assert_eq!(edge.target, ObjectRef::table(Some("ERP"), "USERS"));
        assert_eq!(edge.rel_type, RelationshipType::BelongsTo);
        assert_eq!(edge.metadata.source_columns, vec!["EMAIL"]);
    }

    #[test]
    fn test_trigger_fires_on_resolution() {
        let mut meta = SchemaMetadata::new();
        meta = meta
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "ORDERS".to_string(),
                ..Default::default()
            })
            .with_trigger(TriggerMetadata {
                owner: Some("ERP".to_string()),
                name: "TRG_ORDERS_AUDIT".to_string(),
                table_owner: Some("ERP".to_string()),
                table_name: "ORDERS".to_string(),
                base_object_type: Some(ObjectType::Table),
                trigger_type: Some("AFTER STATEMENT".to_string()),
                triggering_event: Some("INSERT OR UPDATE".to_string()),
                status: Some("ENABLED".to_string()),
            });

        let graph = RelationshipGraph::build(meta);
        let trgs = graph.triggers_for_table(&ObjectRef::table(Some("ERP"), "ORDERS"));
        assert_eq!(trgs.len(), 1);
        let edge = trgs[0];
        assert_eq!(
            edge.source,
            ObjectRef::trigger(Some("ERP"), "TRG_ORDERS_AUDIT")
        );
        assert_eq!(edge.target, ObjectRef::table(Some("ERP"), "ORDERS"));
        assert_eq!(edge.rel_type, RelationshipType::FiresOn);
    }

    #[test]
    fn test_view_and_routine_depends_on_resolution() {
        let mut meta = SchemaMetadata::new();
        meta = meta
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "INVENTORY_LEDGER".to_string(),
                ..Default::default()
            })
            .with_view(ViewMetadata {
                owner: Some("ERP".to_string()),
                name: "V_INVENTORY_SUMMARY".to_string(),
                dependencies: vec![DependencyMetadata {
                    owner: Some("ERP".to_string()),
                    name: "V_INVENTORY_SUMMARY".to_string(),
                    object_type: ObjectType::View,
                    referenced_owner: Some("ERP".to_string()),
                    referenced_name: "INVENTORY_LEDGER".to_string(),
                    referenced_type: ObjectType::Table,
                    referenced_link_name: None,
                }],
                ..Default::default()
            })
            .with_routine(RoutineMetadata {
                owner: Some("ERP".to_string()),
                name: "PKG_INVENTORY".to_string(),
                routine_type: RoutineType::Package,
                comment: None,
                dependencies: vec![DependencyMetadata {
                    owner: Some("ERP".to_string()),
                    name: "PKG_INVENTORY".to_string(),
                    object_type: ObjectType::Package,
                    referenced_owner: Some("ERP".to_string()),
                    referenced_name: "INVENTORY_LEDGER".to_string(),
                    referenced_type: ObjectType::Table,
                    referenced_link_name: None,
                }],
            });

        let graph = RelationshipGraph::build(meta);
        assert_eq!(graph.edge_count(), 2);

        let deps = graph.dependents_of(&ObjectRef::table(Some("ERP"), "INVENTORY_LEDGER"));
        assert_eq!(deps.len(), 2);
    }

    #[test]
    fn test_synonym_points_to_resolution() {
        let mut meta = SchemaMetadata::new();
        meta = meta
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "PRODUCTS".to_string(),
                ..Default::default()
            })
            .with_synonym(SynonymMetadata {
                owner: Some("PUBLIC".to_string()),
                name: "SYN_PROD".to_string(),
                target_owner: Some("ERP".to_string()),
                target_name: "PRODUCTS".to_string(),
                target_type: Some(ObjectType::Table),
                db_link: None,
                is_public: true,
            });

        let graph = RelationshipGraph::build(meta);
        let syns = graph.synonyms_for_target(&ObjectRef::table(Some("ERP"), "PRODUCTS"));
        assert_eq!(syns.len(), 1);
        let edge = syns[0];
        assert_eq!(edge.source, ObjectRef::synonym(Some("PUBLIC"), "SYN_PROD"));
        assert_eq!(edge.target, ObjectRef::table(Some("ERP"), "PRODUCTS"));
        assert_eq!(edge.rel_type, RelationshipType::PointsTo);
    }

    #[test]
    fn test_missing_or_external_target_graceful() {
        // FK, Synonym, and View point to targets outside extracted scope
        let mut meta = SchemaMetadata::new();
        meta = meta
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "LOCAL_TABLE".to_string(),
                constraints: vec![ConstraintMetadata {
                    name: "FK_REMOTE_HR".to_string(),
                    table_name: "LOCAL_TABLE".to_string(),
                    table_owner: Some("ERP".to_string()),
                    constraint_type: Some(ConstraintType::ForeignKey),
                    columns: vec!["DEPT_ID".to_string()],
                    r_owner: Some("HR".to_string()),
                    r_table_name: Some("DEPARTMENTS".to_string()),
                    r_columns: vec!["ID".to_string()],
                    ..Default::default()
                }],
                ..Default::default()
            })
            .with_synonym(SynonymMetadata {
                owner: Some("ERP".to_string()),
                name: "SYN_REMOTE".to_string(),
                target_owner: Some("GL".to_string()),
                target_name: "ACCOUNTS".to_string(),
                target_type: Some(ObjectType::Table),
                db_link: Some("REMOTE_DB".to_string()),
                is_public: false,
            })
            .with_view(ViewMetadata {
                owner: Some("ERP".to_string()),
                name: "V_SYS".to_string(),
                dependencies: vec![DependencyMetadata {
                    owner: Some("ERP".to_string()),
                    name: "V_SYS".to_string(),
                    object_type: ObjectType::View,
                    referenced_owner: Some("SYS".to_string()),
                    referenced_name: "DUAL".to_string(),
                    referenced_type: ObjectType::Table,
                    referenced_link_name: None,
                }],
                ..Default::default()
            });

        // Graph synthesis must NOT panic or crash
        let graph = RelationshipGraph::build(meta);
        assert_eq!(graph.edge_count(), 3);

        let ext_nodes = graph.external_nodes();
        assert_eq!(ext_nodes.len(), 3);

        let hr_dept = ObjectRef::table(Some("HR"), "DEPARTMENTS");
        assert!(graph.is_external(&hr_dept));

        let sys_dual = ObjectRef::table(Some("SYS"), "DUAL");
        assert!(graph.is_external(&sys_dual));

        for edge in graph.edges() {
            assert!(edge.metadata.is_external);
        }
    }

    #[test]
    fn test_deterministic_edge_ordering() {
        // Feed objects in reverse/jumbled order and verify edges maintain strict sorted ordering
        let mut meta = SchemaMetadata::new();
        meta = meta
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "Z_TABLE".to_string(),
                constraints: vec![ConstraintMetadata {
                    name: "FK_Z_A".to_string(),
                    table_name: "Z_TABLE".to_string(),
                    table_owner: Some("ERP".to_string()),
                    constraint_type: Some(ConstraintType::ForeignKey),
                    columns: vec!["A_ID".to_string()],
                    r_owner: Some("ERP".to_string()),
                    r_table_name: Some("A_TABLE".to_string()),
                    r_columns: vec!["ID".to_string()],
                    ..Default::default()
                }],
                ..Default::default()
            })
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "A_TABLE".to_string(),
                constraints: vec![ConstraintMetadata {
                    name: "FK_A_M".to_string(),
                    table_name: "A_TABLE".to_string(),
                    table_owner: Some("ERP".to_string()),
                    constraint_type: Some(ConstraintType::ForeignKey),
                    columns: vec!["M_ID".to_string()],
                    r_owner: Some("ERP".to_string()),
                    r_table_name: Some("M_TABLE".to_string()),
                    r_columns: vec!["ID".to_string()],
                    ..Default::default()
                }],
                ..Default::default()
            })
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "M_TABLE".to_string(),
                ..Default::default()
            });

        let graph = RelationshipGraph::build(meta);
        let edges: Vec<_> = graph.edges().collect();
        assert_eq!(edges.len(), 2);

        // Edge from A_TABLE must strictly precede edge from Z_TABLE
        assert_eq!(edges[0].source.name, "A_TABLE");
        assert_eq!(edges[1].source.name, "Z_TABLE");
    }

    #[test]
    fn test_frd_section_9_markdown_rendering() {
        let edge = RelationshipEdge::new(
            ObjectRef::table(Some("ERP"), "INVENTORY_LEDGER"),
            ObjectRef::table(Some("ERP"), "PRODUCTS"),
            RelationshipType::ForeignKey,
            RelationshipMetadata {
                constraint_name: Some("FK_LEDGER_PRODUCT".to_string()),
                source_columns: vec!["PRODUCT_CODE".to_string()],
                target_columns: vec!["PRODUCT_CODE".to_string()],
                delete_rule: None,
                is_external: false,
                properties: BTreeMap::new(),
            },
        );

        let md = edge.to_markdown();
        let expected = "\
# Relationship: INVENTORY_LEDGER → PRODUCTS

## Type

Foreign key

## Source

- Table: INVENTORY_LEDGER
- Column: PRODUCT_CODE

## Target

- Table: PRODUCTS
- Column: PRODUCT_CODE

## Constraint

FK_LEDGER_PRODUCT
";
        assert_eq!(md, expected);
        assert_eq!(edge.suggested_filename(), "PRODUCTS_FK_LEDGER_PRODUCT.md");
    }

    #[test]
    fn test_cycle_detection_and_topological_sort() {
        let mut meta = SchemaMetadata::new();
        meta = meta
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "NODE_A".to_string(),
                constraints: vec![ConstraintMetadata {
                    name: "FK_A_B".to_string(),
                    table_name: "NODE_A".to_string(),
                    table_owner: Some("ERP".to_string()),
                    constraint_type: Some(ConstraintType::ForeignKey),
                    r_owner: Some("ERP".to_string()),
                    r_table_name: Some("NODE_B".to_string()),
                    ..Default::default()
                }],
                ..Default::default()
            })
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "NODE_B".to_string(),
                constraints: vec![ConstraintMetadata {
                    name: "FK_B_A".to_string(),
                    table_name: "NODE_B".to_string(),
                    table_owner: Some("ERP".to_string()),
                    constraint_type: Some(ConstraintType::ForeignKey),
                    r_owner: Some("ERP".to_string()),
                    r_table_name: Some("NODE_A".to_string()),
                    ..Default::default()
                }],
                ..Default::default()
            });

        let graph = RelationshipGraph::build(meta);
        let cycles = graph.find_cycles();
        assert!(
            !cycles.is_empty(),
            "Should detect cycle between NODE_A and NODE_B"
        );

        let sort_res = graph.topological_sort();
        assert!(
            sort_res.is_err(),
            "Cyclic graph must return Err on topological sort"
        );
    }

    #[test]
    fn test_mermaid_and_dot_export() {
        let mut meta = SchemaMetadata::new();
        meta = meta
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "T1".to_string(),
                ..Default::default()
            })
            .with_table(TableMetadata {
                owner: Some("ERP".to_string()),
                name: "T2".to_string(),
                constraints: vec![ConstraintMetadata {
                    name: "FK_T2_T1".to_string(),
                    table_name: "T2".to_string(),
                    table_owner: Some("ERP".to_string()),
                    constraint_type: Some(ConstraintType::ForeignKey),
                    r_owner: Some("ERP".to_string()),
                    r_table_name: Some("T1".to_string()),
                    ..Default::default()
                }],
                ..Default::default()
            });

        let graph = RelationshipGraph::build(meta);
        let mermaid = graph.to_mermaid();
        assert!(mermaid.starts_with("graph TD\n"));
        assert!(mermaid.contains("ERP_T2"));
        assert!(mermaid.contains("ERP_T1"));

        let dot = graph.to_dot();
        assert!(dot.contains("digraph SchemaRelationships"));
        assert!(dot.contains("\"ERP.T2\" -> \"ERP.T1\""));
    }

    #[test]
    fn test_resolve_model_integration() {
        let mut model = SchemaModel::new();

        let mut t1 = core_model::Table::new(ObjectKey::new("ERP", "PRODUCTS"));
        t1.add_constraint(core_model::Constraint::primary_key(
            "PK_PRODUCTS",
            vec!["PRODUCT_CODE".to_string()],
        ));
        model.tables.insert(t1.key.clone(), t1);

        let mut t2 = core_model::Table::new(ObjectKey::new("ERP", "INVENTORY_LEDGER"));
        t2.add_constraint(core_model::Constraint::foreign_key(
            "FK_LEDGER_PRODUCT",
            vec!["PRODUCT_CODE".to_string()],
            ObjectKey::new("ERP", "PRODUCTS"),
            vec!["PRODUCT_CODE".to_string()],
        ));
        model.tables.insert(t2.key.clone(), t2);

        let idx = core_model::Index::new(
            ObjectKey::new("ERP", "IDX_LEDGER"),
            ObjectKey::new("ERP", "INVENTORY_LEDGER"),
            "NORMAL",
            false,
        );
        model.indexes.insert(idx.key.clone(), idx);

        let trg = core_model::Trigger::new(
            ObjectKey::new("ERP", "TRG_AUDIT"),
            Some(ObjectKey::new("ERP", "INVENTORY_LEDGER")),
            "BEFORE EACH ROW",
            "INSERT",
        );
        model.triggers.insert(trg.key.clone(), trg);

        let graph = RelationshipGraph::resolve_model(&mut model);

        assert_eq!(graph.edge_count(), 3);
        assert_eq!(model.relationships.len(), 3);

        let ledger_tab = model.tables.get(&ObjectKey::new("ERP", "INVENTORY_LEDGER")).unwrap();
        assert!(ledger_tab.indexes.contains(&ObjectKey::new("ERP", "IDX_LEDGER")));
        assert!(ledger_tab.triggers.contains(&ObjectKey::new("ERP", "TRG_AUDIT")));
        assert!(ledger_tab.dependencies.contains(&ObjectKey::new("ERP", "PRODUCTS")));

        let products_tab = model.tables.get(&ObjectKey::new("ERP", "PRODUCTS")).unwrap();
        assert!(products_tab.referenced_by.contains(&ObjectKey::new("ERP", "INVENTORY_LEDGER")));
    }
}
