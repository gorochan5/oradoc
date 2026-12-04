pub mod index;
pub mod package;
pub mod relationship;
pub mod routine;
pub mod synonym;
pub mod table;
pub mod trigger;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use serde::{Deserialize, Serialize};

// Re-exports of all core domain AST types
pub use index::{Index, IndexColumn};
pub use package::Package;
pub use relationship::{PhysicalRelationType, Relationship};
pub use routine::{ParameterMode, Routine, RoutineParameter, RoutineType};
pub use synonym::Synonym;
pub use table::{Column, Constraint, ConstraintType, Table};
pub use trigger::Trigger;

/// Canonical unique identifier for any Oracle schema object.
///
/// Ref: SRS.md §11, §21; FRD.md UC-05, UC-06.
/// Implements deterministic ordering via `Ord` and `PartialOrd`
/// based on `(owner, name)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectKey {
    /// Schema owner identifier (e.g. "HR", "SYSTEM", "PUBLIC").
    pub owner: String,
    /// Object name in uppercase canonical form.
    pub name: String,
}

impl Serialize for ObjectKey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        if self.owner.is_empty() {
            serializer.serialize_str(&self.name)
        } else {
            serializer.serialize_str(&format!("{}.{}", self.owner, self.name))
        }
    }
}

impl<'de> Deserialize<'de> for ObjectKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct ObjectKeyVisitor;

        impl<'de> serde::de::Visitor<'de> for ObjectKeyVisitor {
            type Value = ObjectKey;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a string in format 'OWNER.NAME' or a map with owner and name")
            }

            fn visit_str<E>(self, value: &str) -> Result<ObjectKey, E>
            where
                E: serde::de::Error,
            {
                if let Some((owner, name)) = value.split_once('.') {
                    Ok(ObjectKey::new(owner, name))
                } else {
                    Ok(ObjectKey::new("", value))
                }
            }

            fn visit_map<M>(self, mut access: M) -> Result<ObjectKey, M::Error>
            where
                M: serde::de::MapAccess<'de>,
            {
                let mut owner = None;
                let mut name = None;

                while let Some(key) = access.next_key::<String>()? {
                    match key.as_str() {
                        "owner" => owner = Some(access.next_value::<String>()?),
                        "name" => name = Some(access.next_value::<String>()?),
                        _ => {
                            let _ = access.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }

                let name = name.ok_or_else(|| serde::de::Error::missing_field("name"))?;
                let owner = owner.unwrap_or_default();
                Ok(ObjectKey::new(owner, name))
            }
        }

        deserializer.deserialize_any(ObjectKeyVisitor)
    }
}

impl std::str::FromStr for ObjectKey {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some((owner, name)) = s.split_once('.') {
            Ok(Self::new(owner, name))
        } else {
            Ok(Self::new("", s))
        }
    }
}

impl ObjectKey {
    /// Constructs a new `ObjectKey`.
    #[must_use]
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            owner: owner.into(),
            name: name.into(),
        }
    }

    /// Returns a reference to the owner string.
    #[must_use]
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// Returns a reference to the object name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl fmt::Display for ObjectKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.owner.is_empty() {
            write!(f, "{}", self.name)
        } else {
            write!(f, "{}.{}", self.owner, self.name)
        }
    }
}

impl<S1: Into<String>, S2: Into<String>> From<(S1, S2)> for ObjectKey {
    fn from((owner, name): (S1, S2)) -> Self {
        Self::new(owner, name)
    }
}

/// Supported Oracle object types.
///
/// Ref: SRS.md §10, §11; FRD.md §5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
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
}

impl ObjectType {
    /// Returns the Oracle DDL object type identifier string used in `DBMS_METADATA.GET_DDL`.
    #[must_use]
    pub const fn ddl_type_name(&self) -> &'static str {
        match self {
            Self::Table => "TABLE",
            Self::View => "VIEW",
            Self::Function => "FUNCTION",
            Self::Procedure => "PROCEDURE",
            Self::Package => "PACKAGE",
            Self::PackageSpec => "PACKAGE_SPEC",
            Self::PackageBody => "PACKAGE_BODY",
            Self::Index => "INDEX",
            Self::Trigger => "TRIGGER",
            Self::Synonym => "SYNONYM",
        }
    }

    /// Returns the plural directory name matching `schema/` directory layout.
    #[must_use]
    pub const fn directory_name(&self) -> &'static str {
        match self {
            Self::Table => "tables",
            Self::View => "views",
            Self::Function => "functions",
            Self::Procedure => "procedures",
            Self::Package | Self::PackageSpec | Self::PackageBody => "packages",
            Self::Index => "indexes",
            Self::Trigger => "triggers",
            Self::Synonym => "synonyms",
        }
    }
}

impl fmt::Display for ObjectType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Table => write!(f, "Table"),
            Self::View => write!(f, "View"),
            Self::Function => write!(f, "Function"),
            Self::Procedure => write!(f, "Procedure"),
            Self::Package => write!(f, "Package"),
            Self::PackageSpec => write!(f, "Package Spec"),
            Self::PackageBody => write!(f, "Package Body"),
            Self::Index => write!(f, "Index"),
            Self::Trigger => write!(f, "Trigger"),
            Self::Synonym => write!(f, "Synonym"),
        }
    }
}

/// Comprehensive intermediate schema model representing extracted Oracle database structures.
///
/// Ref: SRS.md §11 (Internal Domain Model), §21 (Determinism); FRD.md §10 (Top-Level Index).
/// All internal collections strictly utilize `BTreeMap` and `BTreeSet` to guarantee
/// deterministic iteration, serialization, and reproducible documentation generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SchemaModel {
    /// Relational tables indexed by canonical `ObjectKey`.
    pub tables: BTreeMap<ObjectKey, Table>,
    /// Views indexed by canonical `ObjectKey`.
    pub views: BTreeMap<ObjectKey, Table>,
    /// Standalone stored functions and procedures indexed by canonical `ObjectKey`.
    pub routines: BTreeMap<ObjectKey, Routine>,
    /// PL/SQL packages indexed by canonical `ObjectKey`.
    pub packages: BTreeMap<ObjectKey, Package>,
    /// Indexes indexed by canonical `ObjectKey`.
    pub indexes: BTreeMap<ObjectKey, Index>,
    /// Database triggers indexed by canonical `ObjectKey`.
    pub triggers: BTreeMap<ObjectKey, Trigger>,
    /// Synonyms indexed by canonical `ObjectKey`.
    pub synonyms: BTreeMap<ObjectKey, Synonym>,
    /// Deterministic set of physical relationships between database objects.
    pub relationships: BTreeSet<Relationship>,
    /// Top-level extraction metadata (e.g. source, timestamp, version).
    pub metadata: BTreeMap<String, String>,
}

impl SchemaModel {
    /// Creates an empty `SchemaModel`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the total count of all cataloged schema objects.
    #[must_use]
    pub fn total_objects(&self) -> usize {
        self.tables.len()
            + self.views.len()
            + self.routines.len()
            + self.packages.len()
            + self.indexes.len()
            + self.triggers.len()
            + self.synonyms.len()
    }

    /// Summarizes object counts by object type deterministically.
    #[must_use]
    pub fn object_counts(&self) -> BTreeMap<ObjectType, usize> {
        let mut counts = BTreeMap::new();
        counts.insert(ObjectType::Table, self.tables.len());
        counts.insert(ObjectType::View, self.views.len());

        let func_count = self.routines.values().filter(|r| r.is_function()).count();
        let proc_count = self.routines.values().filter(|r| r.is_procedure()).count();
        counts.insert(ObjectType::Function, func_count);
        counts.insert(ObjectType::Procedure, proc_count);

        counts.insert(ObjectType::Package, self.packages.len());
        counts.insert(ObjectType::Index, self.indexes.len());
        counts.insert(ObjectType::Trigger, self.triggers.len());
        counts.insert(ObjectType::Synonym, self.synonyms.len());
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_object_key_ordering_and_display() {
        let key_a = ObjectKey::new("HR", "EMPLOYEES");
        let key_b = ObjectKey::new("HR", "DEPARTMENTS");
        let key_c = ObjectKey::new("FINANCE", "ACCOUNTS");
        let key_empty = ObjectKey::new("", "GLOBAL_SEQ");

        assert_eq!(key_a.to_string(), "HR.EMPLOYEES");
        assert_eq!(key_empty.to_string(), "GLOBAL_SEQ");

        // Canonical BTreeSet ordering test
        let mut set = BTreeSet::new();
        set.insert(key_a.clone());
        set.insert(key_b.clone());
        set.insert(key_c.clone());

        let ordered: Vec<_> = set.into_iter().collect();
        assert_eq!(ordered[0], key_c); // FINANCE comes before HR
        assert_eq!(ordered[1], key_b); // HR.DEPARTMENTS comes before HR.EMPLOYEES
        assert_eq!(ordered[2], key_a);
    }

    #[test]
    fn test_table_and_columns_and_constraints() {
        let table_key = ObjectKey::new("ERP", "INVENTORY_LEDGER");
        let mut table = Table::new(table_key.clone());
        table.comment = Some("Inventory ledger movements table".to_string());
        table.ddl = Some("CREATE TABLE ERP.INVENTORY_LEDGER ...".to_string());

        let col1 = Column::new("PRODUCT_CODE", "VARCHAR2(20)", false, 1)
            .with_comment("Product code");
        let col2 = Column::new("QUANTITY", "NUMBER(14,4)", false, 2)
            .with_default("0");
        table.add_column(col2);
        table.add_column(col1); // added out-of-order to test position sorting

        assert_eq!(table.columns[0].name, "PRODUCT_CODE");
        assert_eq!(table.columns[1].name, "QUANTITY");
        assert_eq!(table.column("product_code").unwrap().data_type, "VARCHAR2(20)");

        let pk = Constraint::primary_key("PK_INVENTORY_LEDGER", vec!["PRODUCT_CODE".to_string()]);
        let fk = Constraint::foreign_key(
            "FK_LEDGER_PRODUCT",
            vec!["PRODUCT_CODE".to_string()],
            ObjectKey::new("ERP", "PRODUCTS"),
            vec!["PRODUCT_CODE".to_string()],
        );
        table.add_constraint(fk);
        table.add_constraint(pk);

        assert!(table.primary_key().is_some());
        assert_eq!(table.foreign_keys().count(), 1);
    }

    #[test]
    fn test_constraint_type_parsing() {
        assert_eq!(
            ConstraintType::from_oracle_code("P", None),
            ConstraintType::PrimaryKey
        );
        assert_eq!(
            ConstraintType::from_oracle_code("R", None),
            ConstraintType::ForeignKey
        );
        assert_eq!(
            ConstraintType::from_oracle_code("U", None),
            ConstraintType::Unique
        );
        assert_eq!(
            ConstraintType::from_oracle_code("C", Some("STATUS IN ('A','I')")),
            ConstraintType::Check
        );
        assert_eq!(
            ConstraintType::from_oracle_code("C", Some("\"ID\" IS NOT NULL")),
            ConstraintType::NotNull
        );
        assert_eq!(
            ConstraintType::from_oracle_code("O", None),
            ConstraintType::Other("O".to_string())
        );
    }

    #[test]
    fn test_package_spec_and_body_separation() {
        let pkg_key = ObjectKey::new("ERP", "PKG_FINANCE");
        let pkg = Package::new(pkg_key)
            .with_spec_ddl("CREATE OR REPLACE PACKAGE ERP.PKG_FINANCE AS ... END;")
            .with_body_ddl("CREATE OR REPLACE PACKAGE BODY ERP.PKG_FINANCE AS ... END;");

        assert!(pkg.has_spec());
        assert!(pkg.has_body());
        assert!(!pkg.spec_ddl.as_deref().unwrap().contains("PACKAGE AS"));
        assert!(pkg.body_ddl.as_deref().unwrap().contains("PACKAGE BODY"));
    }

    #[test]
    fn test_routine_functions_and_procedures() {
        let func = Routine::function(
            ObjectKey::new("ERP", "FN_CALC_TAX"),
            Some("NUMBER".to_string()),
        );
        assert!(func.is_function());
        assert!(!func.is_procedure());
        assert_eq!(func.routine_type.ddl_type_name(), "FUNCTION");

        let proc = Routine::procedure(ObjectKey::new("ERP", "PR_PROCESS_ORDER"));
        assert!(proc.is_procedure());
        assert!(!proc.is_function());
        assert_eq!(proc.routine_type.ddl_type_name(), "PROCEDURE");
    }

    #[test]
    fn test_synonyms_public_and_private() {
        let target = ObjectKey::new("ERP", "INVENTORY_LEDGER");
        let priv_syn = Synonym::new(ObjectKey::new("APP_USER", "LEDGER"), target.clone());
        assert!(!priv_syn.is_public);
        assert_eq!(priv_syn.points_to(), &target);

        let pub_syn = Synonym::public("PUB_LEDGER", target.clone());
        assert!(pub_syn.is_public);
        assert_eq!(pub_syn.key.owner, "PUBLIC");
    }

    #[test]
    fn test_triggers_and_indexes() {
        let table_key = ObjectKey::new("ERP", "INVENTORY_LEDGER");
        let trig = Trigger::new(
            ObjectKey::new("ERP", "TRG_LEDGER_BI"),
            Some(table_key.clone()),
            "BEFORE EACH ROW",
            "INSERT",
        );
        assert_eq!(trig.base_object, Some(table_key.clone()));

        let mut idx = Index::new(
            ObjectKey::new("ERP", "IDX_LEDGER_PROD"),
            table_key.clone(),
            "NORMAL",
            false,
        );
        idx.columns.push(IndexColumn::new("PRODUCT_CODE", 1, "ASC"));
        assert_eq!(idx.column_names(), vec!["PRODUCT_CODE"]);
    }

    #[test]
    fn test_relationships_and_ordering() {
        let ledger = ObjectKey::new("ERP", "INVENTORY_LEDGER");
        let products = ObjectKey::new("ERP", "PRODUCTS");
        let idx_key = ObjectKey::new("ERP", "IDX_LEDGER_PROD");
        let trg_key = ObjectKey::new("ERP", "TRG_LEDGER_BI");
        let syn_key = ObjectKey::new("PUBLIC", "SYN_LEDGER");

        let r_fk = Relationship::foreign_key(
            ledger.clone(),
            products.clone(),
            vec!["PRODUCT_CODE".to_string()],
            vec!["PRODUCT_CODE".to_string()],
            Some("FK_LEDGER_PRODUCT".to_string()),
        );
        assert_eq!(r_fk.rel_type, PhysicalRelationType::ForeignKey);
        assert_eq!(r_fk.constraint_name(), Some("FK_LEDGER_PRODUCT"));

        let r_idx = Relationship::index_to_table(
            idx_key,
            ledger.clone(),
            vec!["PRODUCT_CODE".to_string()],
        );
        assert_eq!(r_idx.rel_type, PhysicalRelationType::IndexToTable);

        let r_trg = Relationship::trigger_to_table(trg_key, ledger.clone());
        assert_eq!(r_trg.rel_type, PhysicalRelationType::TriggerToTable);

        let r_dep = Relationship::depends_on(ledger.clone(), products.clone());
        assert_eq!(r_dep.rel_type, PhysicalRelationType::DependsOn);

        let r_syn = Relationship::points_to(syn_key, ledger.clone());
        assert_eq!(r_syn.rel_type, PhysicalRelationType::PointsTo);

        // Verify deterministic insertion into BTreeSet
        let mut rel_set = BTreeSet::new();
        rel_set.insert(r_fk.clone());
        rel_set.insert(r_idx);
        rel_set.insert(r_trg);
        rel_set.insert(r_dep);
        rel_set.insert(r_syn);
        assert_eq!(rel_set.len(), 5);
    }

    #[test]
    fn test_schema_model_serialization_round_trip() {
        let mut schema = SchemaModel::new();
        let table_key = ObjectKey::new("ERP", "INVENTORY_LEDGER");
        let mut table = Table::new(table_key.clone());
        table.columns.push(Column::new("PRODUCT_CODE", "VARCHAR2(20)", false, 1));
        schema.tables.insert(table_key.clone(), table);

        let proc_key = ObjectKey::new("ERP", "PR_CALC");
        schema.routines.insert(proc_key.clone(), Routine::procedure(proc_key));

        assert_eq!(schema.total_objects(), 2);
        let counts = schema.object_counts();
        assert_eq!(counts.get(&ObjectType::Table), Some(&1));
        assert_eq!(counts.get(&ObjectType::Procedure), Some(&1));
        assert_eq!(counts.get(&ObjectType::Function), Some(&0));

        // Test TOML serialization round-trip for caching / offline fixtures
        let toml_str = toml::to_string(&schema).expect("Schema serialization should succeed");
        let deserialized: SchemaModel =
            toml::from_str(&toml_str).expect("Schema deserialization should succeed");
        assert_eq!(schema, deserialized);
    }
}
