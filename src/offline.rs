//! Offline simulation engine, fixtures factory, and deterministic verification runner.
//!
//! Complies with:
//! - SRS.md §4.1: Extract before render — schema AST decoupled from live Oracle connectivity
//! - SRS.md §11: Internal Domain Model — intermediate representation
//! - SRS.md §22: Testing Requirements — offline verification, deterministic golden layouts
//! - FRD.md §18: Renderer Tests — deterministic paths, ordering, headings, SQL output,
//!   package spec/body separation, relationship links, LF line endings
//!
//! Provides:
//! 1. Bidirectional serialization/deserialization of `SchemaModel` AST to JSON and TOML.
//! 2. `MockErpSchemaBuilder` and `mock_erp_schema()` factory for enterprise ERP schemas
//!    (`INVENTORY_LEDGER`, `PRODUCTS`, `V_INVENTORY_SUMMARY`, `PKG_FINANCE`, `TRG_LEDGER_AUDIT`, `SYN_PRODUCTS`, etc.).
//! 3. Relationship graph synthesis integration bridge without Oracle connectivity.
//! 4. Complete offline filesystem renderer executing directly into temporary directories.
//! 5. Bit-for-bit structural validation verifying directory layouts, file ownership,
//!    standard headers, package spec/body separation, and strict Unix LF line endings.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::graph::RelationshipGraph;
use crate::model::{
    Column, Constraint, Index, IndexColumn, ObjectKey, ObjectType, Package,
    Routine, RoutineParameter, RoutineType, SchemaModel, Synonym, Table,
    Trigger,
};
use crate::render::{
    render_schema_model_to_dir,
    sql::normalize_line_endings,
};

/// Type alias for the top-level schema AST model.
pub type Schema = SchemaModel;

// -----------------------------------------------------------------------------
// Execution & Verification Models
// -----------------------------------------------------------------------------

/// Summary result of an offline simulation and render execution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineExecutionResult {
    /// Root directory hosting the generation output.
    pub root_dir: PathBuf,
    /// Absolute directory of the generated `schema/` folder.
    pub schema_dir: PathBuf,
    /// Deterministic set of relative file paths created under `root_dir`.
    pub files_created: BTreeSet<PathBuf>,
    /// Total bytes written across all generated artifacts.
    pub total_bytes_written: u64,
    /// Cataloged object counts per object type.
    pub object_counts: BTreeMap<ObjectType, usize>,
    /// Number of directed physical relationships synthesized.
    pub relationships_synthesized: usize,
}

/// Detailed verification report validating rendered schema integrity.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VerificationReport {
    /// Total count of inspected files.
    pub total_files: usize,
    /// Confirms presence of top-level `schema/README.md`.
    pub has_readme: bool,
    /// Total `.sql` files detected.
    pub sql_files_count: usize,
    /// Total `.md` files detected.
    pub md_files_count: usize,
    /// Total atomic relationship markdown files detected.
    pub relationship_files_count: usize,
    /// Strictly confirms all files contain only Unix LF (`\n`) line endings.
    pub all_unix_lf: bool,
    /// Strictly confirms all SQL files contain standard oradoc headers.
    pub headers_valid: bool,
    /// Confirms packages maintain distinct `spec.sql` and `body.sql` files.
    pub spec_body_separated: bool,
    /// Collection of any discrepancies or format violations encountered.
    pub errors: Vec<String>,
}

impl VerificationReport {
    /// Returns `true` if all structural assertions and format requirements passed.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
            && self.has_readme
            && self.all_unix_lf
            && self.headers_valid
            && self.spec_body_separated
    }
}

// -----------------------------------------------------------------------------
// AST Serialization & Deserialization (JSON / TOML)
// -----------------------------------------------------------------------------

/// Serializes a `SchemaModel` AST to deterministic, pretty-printed JSON.
pub fn serialize_schema_json(schema: &SchemaModel) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(schema)
}

/// Deserializes a `SchemaModel` AST from a JSON string.
pub fn deserialize_schema_json(json_str: &str) -> Result<SchemaModel, serde_json::Error> {
    serde_json::from_str(json_str)
}

/// Persists a `SchemaModel` AST as a JSON file to disk.
pub fn save_schema_json_file(schema: &SchemaModel, path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create parent directory for {}", path.display()))?;
    }
    let json = serialize_schema_json(schema)
        .context("Failed to serialize schema AST to JSON")?;
    let normalized = normalize_line_endings(&json);
    fs::write(path, normalized)
        .with_context(|| format!("Failed to write schema JSON to {}", path.display()))?;
    Ok(())
}

/// Loads and deserializes a `SchemaModel` AST from a JSON file on disk.
pub fn load_schema_json_file(path: impl AsRef<Path>) -> Result<SchemaModel> {
    let path = path.as_ref();
    let content = fs::read_to_string(path)
        .with_context(|| format!("Failed to read schema JSON file at {}", path.display()))?;
    let schema = deserialize_schema_json(&content)
        .with_context(|| format!("Failed to parse schema JSON from {}", path.display()))?;
    Ok(schema)
}

/// Serializes a `SchemaModel` AST to a deterministic TOML document.
pub fn serialize_schema_toml(schema: &SchemaModel) -> Result<String, toml::ser::Error> {
    toml::to_string_pretty(schema)
}

/// Deserializes a `SchemaModel` AST from a TOML string.
pub fn deserialize_schema_toml(toml_str: &str) -> Result<SchemaModel, toml::de::Error> {
    toml::from_str(toml_str)
}

/// Persists a `SchemaModel` AST as a TOML file to disk.
pub fn save_schema_toml_file(schema: &SchemaModel, path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create parent directory for {}", path.display()))?;
    }
    let toml = serialize_schema_toml(schema)
        .context("Failed to serialize schema AST to TOML")?;
    let normalized = normalize_line_endings(&toml);
    fs::write(path, normalized)
        .with_context(|| format!("Failed to write schema TOML to {}", path.display()))?;
    Ok(())
}

/// Loads and deserializes a `SchemaModel` AST from a TOML file on disk.
pub fn load_schema_toml_file(path: impl AsRef<Path>) -> Result<SchemaModel> {
    let path = path.as_ref();
    let content = fs::read_to_string(path)
        .with_context(|| format!("Failed to read schema TOML file at {}", path.display()))?;
    let schema = deserialize_schema_toml(&content)
        .with_context(|| format!("Failed to parse schema TOML from {}", path.display()))?;
    Ok(schema)
}

// -----------------------------------------------------------------------------
// Comprehensive Enterprise ERP Schema Builder & Factory
// -----------------------------------------------------------------------------

/// Builder and factory constructing a realistic enterprise ERP database schema AST.
///
/// Models representative business structures:
/// - `INVENTORY_LEDGER`: Inventory movements fact table (PK, FK to `PRODUCTS`, Check, Index, Trigger)
/// - `PRODUCTS`: Products master dimension table (PK, Check, Index)
/// - `V_INVENTORY_SUMMARY`: Analytical view joining `INVENTORY_LEDGER` and `PRODUCTS`
/// - `PKG_FINANCE`: Core financial PL/SQL package with separate specification and body
/// - `TRG_LEDGER_AUDIT`: Audit and calculation row-level trigger on `INVENTORY_LEDGER`
/// - `SYN_PRODUCTS`: Private or public synonym referencing `PRODUCTS`
/// - `FN_CALC_ITEM_BALANCE`: Stored function calculating item stock balance
/// - `SP_MONTHLY_CLOSE`: Stored procedure running monthly accounting close
#[derive(Debug, Clone)]
pub struct MockErpSchemaBuilder {
    owner: String,
    schema: SchemaModel,
}

impl Default for MockErpSchemaBuilder {
    fn default() -> Self {
        Self::new("ERP")
    }
}

impl MockErpSchemaBuilder {
    /// Creates a new builder for the given schema owner identifier.
    #[must_use]
    pub fn new(owner: impl Into<String>) -> Self {
        let owner_str = owner.into();
        let mut schema = SchemaModel::new();
        schema.metadata.insert("source".to_string(), "DEMO_SCHEMA_SIMULATION".to_string());
        schema.metadata.insert("owner".to_string(), owner_str.clone());
        schema.metadata.insert("timestamp".to_string(), "2026-09-30T14:14:50Z".to_string());
        schema.metadata.insert("version".to_string(), "1.0.0".to_string());

        Self {
            owner: owner_str,
            schema,
        }
    }

    /// Appends the `INVENTORY_LEDGER` inventory movements fact table.
    #[must_use]
    pub fn with_table_inventory_ledger(mut self) -> Self {
        let key = ObjectKey::new(&self.owner, "INVENTORY_LEDGER");
        let mut table = Table::new(key.clone());
        table.comment = Some("Fact table for physical and financial inventory movements (analytical ledger).".to_string());
        table.tablespace_name = Some("APP_DATA".to_string());

        // Columns
        table.add_column(
            Column::new("LEDGER_ID", "NUMBER(19,0)", false, 1)
                .with_comment("Sequential primary key of the inventory movement"),
        );
        table.add_column(
            Column::new("PRODUCT_CODE", "VARCHAR2(50)", false, 2)
                .with_comment("Product identifier referencing the PRODUCTS table"),
        );
        table.add_column(
            Column::new("MOVEMENT_DATE", "DATE", false, 3)
                .with_default("SYSDATE")
                .with_comment("Timestamp when the inventory movement was recorded"),
        );
        table.add_column(
            Column::new("MOVEMENT_TYPE", "VARCHAR2(1)", false, 4)
                .with_comment("Movement type: E (Entry/Inbound) or S (Exit/Outbound)"),
        );
        table.add_column(
            Column::new("QUANTITY", "NUMBER(14,4)", false, 5)
                .with_comment("Physical quantity moved for the item"),
        );
        table.add_column(
            Column::new("UNIT_COST", "NUMBER(14,4)", false, 6)
                .with_comment("Unit acquisition or sale cost"),
        );
        table.add_column(
            Column::new("TOTAL_AMOUNT", "NUMBER(18,2)", false, 7)
                .with_comment("Total financial amount of the entry"),
        );
        table.add_column(
            Column::new("DOC_NUMBER", "VARCHAR2(30)", true, 8)
                .with_comment("Source fiscal document or order number"),
        );
        table.add_column(
            Column::new("CREATED_BY", "VARCHAR2(30)", false, 9)
                .with_comment("Identifier of the operator responsible for the transaction"),
        );

        // Constraints
        table.add_constraint(Constraint::primary_key(
            "PK_INVENTORY_LEDGER",
            vec!["LEDGER_ID".to_string()],
        ));
        table.add_constraint(Constraint::foreign_key(
            "FK_LEDGER_PRODUCT",
            vec!["PRODUCT_CODE".to_string()],
            ObjectKey::new(&self.owner, "PRODUCTS"),
            vec!["PRODUCT_CODE".to_string()],
        ));
        table.add_constraint(Constraint::check(
            "CK_LEDGER_MOV_TYPE",
            "MOVEMENT_TYPE IN ('E', 'S')",
        ));
        table.add_constraint(Constraint::check("CK_LEDGER_QTY", "QUANTITY > 0"));

        table.ddl = Some(format!(
            "CREATE TABLE \"{}\".\"INVENTORY_LEDGER\" (\n    \"LEDGER_ID\" NUMBER(19,0) NOT NULL,\n    \"PRODUCT_CODE\" VARCHAR2(50) NOT NULL,\n    \"MOVEMENT_DATE\" DATE DEFAULT SYSDATE NOT NULL,\n    \"MOVEMENT_TYPE\" VARCHAR2(1) NOT NULL,\n    \"QUANTITY\" NUMBER(14,4) NOT NULL,\n    \"UNIT_COST\" NUMBER(14,4) NOT NULL,\n    \"TOTAL_AMOUNT\" NUMBER(18,2) NOT NULL,\n    \"DOC_NUMBER\" VARCHAR2(30),\n    \"CREATED_BY\" VARCHAR2(30) NOT NULL,\n    CONSTRAINT \"PK_INVENTORY_LEDGER\" PRIMARY KEY (\"LEDGER_ID\"),\n    CONSTRAINT \"FK_LEDGER_PRODUCT\" FOREIGN KEY (\"PRODUCT_CODE\") REFERENCES \"{}\".\"PRODUCTS\" (\"PRODUCT_CODE\"),\n    CONSTRAINT \"CK_LEDGER_MOV_TYPE\" CHECK (MOVEMENT_TYPE IN ('E', 'S')),\n    CONSTRAINT \"CK_LEDGER_QTY\" CHECK (QUANTITY > 0)\n) TABLESPACE \"APP_DATA\";",
            self.owner, self.owner
        ));

        self.schema.tables.insert(key, table);
        self
    }

    /// Appends the `PRODUCTS` products dimension table.
    #[must_use]
    pub fn with_table_products(mut self) -> Self {
        let key = ObjectKey::new(&self.owner, "PRODUCTS");
        let mut table = Table::new(key.clone());
        table.comment = Some("Master catalog of items, raw materials, and finished goods.".to_string());
        table.tablespace_name = Some("APP_DATA".to_string());

        // Columns
        table.add_column(
            Column::new("PRODUCT_CODE", "VARCHAR2(50)", false, 1)
                .with_comment("Unique SKU identifier of the product"),
        );
        table.add_column(
            Column::new("DESCRIPTION", "VARCHAR2(200)", false, 2)
                .with_comment("Detailed commercial and technical description of the item"),
        );
        table.add_column(
            Column::new("UNIT_OF_MEASURE", "VARCHAR2(6)", false, 3)
                .with_default("'UN'")
                .with_comment("Default unit of measure (UN, KG, BX, LT)"),
        );
        table.add_column(
            Column::new("UNIT_COST", "NUMBER(14,4)", false, 4)
                .with_comment("Average replacement cost of the product"),
        );
        table.add_column(
            Column::new("LIST_PRICE", "NUMBER(14,4)", false, 5)
                .with_comment("Suggested catalog selling price"),
        );
        table.add_column(
            Column::new("MIN_STOCK", "NUMBER(14,4)", true, 6)
                .with_default("0")
                .with_comment("Minimum stock threshold for automatic replenishment"),
        );
        table.add_column(
            Column::new("IS_ACTIVE", "VARCHAR2(1)", false, 7)
                .with_default("'S'")
                .with_comment("Active status flag: S (Yes), N (No)"),
        );

        // Constraints
        table.add_constraint(Constraint::primary_key(
            "PK_PRODUCTS",
            vec!["PRODUCT_CODE".to_string()],
        ));
        table.add_constraint(Constraint::check("CK_PRODUCTS_ACTIVE", "IS_ACTIVE IN ('S', 'N')"));

        table.ddl = Some(format!(
            "CREATE TABLE \"{}\".\"PRODUCTS\" (\n    \"PRODUCT_CODE\" VARCHAR2(50) NOT NULL,\n    \"DESCRIPTION\" VARCHAR2(200) NOT NULL,\n    \"UNIT_OF_MEASURE\" VARCHAR2(6) DEFAULT 'UN' NOT NULL,\n    \"UNIT_COST\" NUMBER(14,4) NOT NULL,\n    \"LIST_PRICE\" NUMBER(14,4) NOT NULL,\n    \"MIN_STOCK\" NUMBER(14,4) DEFAULT 0,\n    \"IS_ACTIVE\" VARCHAR2(1) DEFAULT 'S' NOT NULL,\n    CONSTRAINT \"PK_PRODUCTS\" PRIMARY KEY (\"PRODUCT_CODE\"),\n    CONSTRAINT \"CK_PRODUCTS_ACTIVE\" CHECK (IS_ACTIVE IN ('S', 'N'))\n) TABLESPACE \"APP_DATA\";",
            self.owner
        ));

        self.schema.tables.insert(key, table);
        self
    }

    /// Appends the `V_INVENTORY_SUMMARY` analytical view.
    #[must_use]
    pub fn with_view_inventory_summary(mut self) -> Self {
        let key = ObjectKey::new(&self.owner, "V_INVENTORY_SUMMARY");
        let mut view = Table::view(key.clone());
        view.comment = Some("Integrated analytical view joining inventory ledger entries with product descriptions.".to_string());

        view.add_column(Column::new("LEDGER_ID", "NUMBER(19,0)", false, 1));
        view.add_column(Column::new("MOVEMENT_DATE", "DATE", false, 2));
        view.add_column(Column::new("PRODUCT_CODE", "VARCHAR2(50)", false, 3));
        view.add_column(Column::new("PRODUCT_DESCRIPTION", "VARCHAR2(200)", false, 4));
        view.add_column(Column::new("UNIT_OF_MEASURE", "VARCHAR2(6)", false, 5));
        view.add_column(Column::new("MOVEMENT_TYPE", "VARCHAR2(1)", false, 6));
        view.add_column(Column::new("QUANTITY", "NUMBER(14,4)", false, 7));
        view.add_column(Column::new("UNIT_COST", "NUMBER(14,4)", false, 8));
        view.add_column(Column::new("TOTAL_AMOUNT", "NUMBER(18,2)", false, 9));

        view.dependencies.insert(ObjectKey::new(&self.owner, "INVENTORY_LEDGER"));
        view.dependencies.insert(ObjectKey::new(&self.owner, "PRODUCTS"));

        view.ddl = Some(format!(
            "CREATE OR REPLACE FORCE VIEW \"{}\".\"V_INVENTORY_SUMMARY\" AS\nSELECT\n    k.LEDGER_ID,\n    k.MOVEMENT_DATE,\n    k.PRODUCT_CODE,\n    p.DESCRIPTION AS PRODUCT_DESCRIPTION,\n    p.UNIT_OF_MEASURE,\n    k.MOVEMENT_TYPE,\n    k.QUANTITY,\n    k.UNIT_COST,\n    k.TOTAL_AMOUNT\nFROM \"{}\".\"INVENTORY_LEDGER\" k\nINNER JOIN \"{}\".\"PRODUCTS\" p ON k.PRODUCT_CODE = p.PRODUCT_CODE;",
            self.owner, self.owner, self.owner
        ));

        self.schema.views.insert(key, view);
        self
    }

    /// Appends the `PKG_FINANCE` package with distinct spec and body DDLs.
    #[must_use]
    pub fn with_pkg_finance(mut self) -> Self {
        let key = ObjectKey::new(&self.owner, "PKG_FINANCE");
        let mut pkg = Package::new(key.clone());
        pkg.comment = Some("Business rules package for inventory valuation and financial movements.".to_string());
        pkg.status_spec = Some("VALID".to_string());
        pkg.status_body = Some("VALID".to_string());
        pkg.subprograms = vec![
            "CALC_AVG_COST".to_string(),
            "UPDATE_STOCK_BALANCE".to_string(),
        ];
        pkg.dependencies.insert(ObjectKey::new(&self.owner, "INVENTORY_LEDGER"));
        pkg.dependencies.insert(ObjectKey::new(&self.owner, "PRODUCTS"));

        pkg.spec_ddl = Some(format!(
            "CREATE OR REPLACE PACKAGE \"{}\".\"PKG_FINANCE\" AS\n    FUNCTION CALC_AVG_COST(p_product_code IN VARCHAR2) RETURN NUMBER;\n    PROCEDURE UPDATE_STOCK_BALANCE(p_product_code IN VARCHAR2, p_qty IN NUMBER);\nEND PKG_FINANCE;",
            self.owner
        ));

        pkg.body_ddl = Some(format!(
            "CREATE OR REPLACE PACKAGE BODY \"{}\".\"PKG_FINANCE\" AS\n    FUNCTION CALC_AVG_COST(p_product_code IN VARCHAR2) RETURN NUMBER IS\n        v_total NUMBER;\n        v_qty   NUMBER;\n    BEGIN\n        SELECT NVL(SUM(TOTAL_AMOUNT), 0), NVL(SUM(QUANTITY), 0)\n        INTO v_total, v_qty\n        FROM \"{}\".\"INVENTORY_LEDGER\"\n        WHERE PRODUCT_CODE = p_product_code AND MOVEMENT_TYPE = 'E';\n        IF v_qty = 0 THEN\n            RETURN 0;\n        END IF;\n        RETURN ROUND(v_total / v_qty, 4);\n    END CALC_AVG_COST;\n\n    PROCEDURE UPDATE_STOCK_BALANCE(p_product_code IN VARCHAR2, p_qty IN NUMBER) IS\n    BEGIN\n        UPDATE \"{}\".\"PRODUCTS\"\n        SET UNIT_COST = CALC_AVG_COST(p_product_code)\n        WHERE PRODUCT_CODE = p_product_code;\n    END UPDATE_STOCK_BALANCE;\nEND PKG_FINANCE;",
            self.owner, self.owner, self.owner
        ));

        self.schema.packages.insert(key, pkg);
        self
    }

    /// Appends the `TRG_LEDGER_AUDIT` trigger firing on `INVENTORY_LEDGER`.
    #[must_use]
    pub fn with_trg_ledger_audit(mut self) -> Self {
        let key = ObjectKey::new(&self.owner, "TRG_LEDGER_AUDIT");
        let base_table = ObjectKey::new(&self.owner, "INVENTORY_LEDGER");
        let mut trg = Trigger::new(
            key.clone(),
            Some(base_table.clone()),
            "BEFORE EACH ROW",
            "INSERT OR UPDATE",
        );
        trg.timing = Some("BEFORE".to_string());
        trg.status = Some("ENABLED".to_string());
        trg.comment = Some("Ensures movement date population and total amount calculation.".to_string());
        trg.dependencies.insert(base_table);

        trg.ddl = Some(format!(
            "CREATE OR REPLACE TRIGGER \"{}\".\"TRG_LEDGER_AUDIT\"\nBEFORE INSERT OR UPDATE ON \"{}\".\"INVENTORY_LEDGER\"\nFOR EACH ROW\nBEGIN\n    IF :NEW.MOVEMENT_DATE IS NULL THEN\n        :NEW.MOVEMENT_DATE := SYSDATE;\n    END IF;\n    :NEW.TOTAL_AMOUNT := ROUND(:NEW.QUANTITY * :NEW.UNIT_COST, 2);\nEND TRG_LEDGER_AUDIT;",
            self.owner, self.owner
        ));

        self.schema.triggers.insert(key, trg);
        self
    }

    /// Appends the `SYN_PRODUCTS` synonym referencing `PRODUCTS`.
    #[must_use]
    pub fn with_syn_products(mut self) -> Self {
        let key = ObjectKey::new(&self.owner, "SYN_PRODUCTS");
        let target = ObjectKey::new(&self.owner, "PRODUCTS");
        let mut syn = Synonym::new(key.clone(), target);
        syn.target_type = Some("TABLE".to_string());
        syn.comment = Some("Convenience synonym for querying the product catalog.".to_string());
        syn.ddl = Some(format!(
            "CREATE OR REPLACE SYNONYM \"{}\".\"SYN_PRODUCTS\" FOR \"{}\".\"PRODUCTS\";",
            self.owner, self.owner
        ));

        self.schema.synonyms.insert(key, syn);
        self
    }

    /// Appends standalone routine `FN_CALC_ITEM_BALANCE`.
    #[must_use]
    pub fn with_routine_fn_calc_balance(mut self) -> Self {
        let key = ObjectKey::new(&self.owner, "FN_CALC_ITEM_BALANCE");
        let mut func = Routine::function(key.clone(), Some("NUMBER".to_string()));
        func.comment = Some("Calculates physical stock balance of a product by summing entries and exits.".to_string());
        func.parameters.push(RoutineParameter {
            name: "P_PRODUCT_CODE".to_string(),
            position: 1,
            data_type: "VARCHAR2".to_string(),
            in_out: crate::model::ParameterMode::In,
            default_value: None,
        });
        func.dependencies.insert(ObjectKey::new(&self.owner, "INVENTORY_LEDGER"));
        func.ddl = Some(format!(
            "CREATE OR REPLACE FUNCTION \"{}\".\"FN_CALC_ITEM_BALANCE\"(P_PRODUCT_CODE IN VARCHAR2) RETURN NUMBER IS\n    v_balance NUMBER;\nBEGIN\n    SELECT NVL(SUM(CASE WHEN MOVEMENT_TYPE = 'E' THEN QUANTITY ELSE -QUANTITY END), 0)\n    INTO v_balance\n    FROM \"{}\".\"INVENTORY_LEDGER\"\n    WHERE PRODUCT_CODE = P_PRODUCT_CODE;\n    RETURN v_balance;\nEND FN_CALC_ITEM_BALANCE;",
            self.owner, self.owner
        ));

        self.schema.routines.insert(key, func);
        self
    }

    /// Appends standalone routine `SP_MONTHLY_CLOSE`.
    #[must_use]
    pub fn with_routine_sp_monthly_close(mut self) -> Self {
        let key = ObjectKey::new(&self.owner, "SP_MONTHLY_CLOSE");
        let mut proc = Routine::procedure(key.clone());
        proc.comment = Some("Monthly accounting close and average cost update procedure.".to_string());
        proc.parameters.push(RoutineParameter {
            name: "P_PERIOD_YM".to_string(),
            position: 1,
            data_type: "VARCHAR2".to_string(),
            in_out: crate::model::ParameterMode::In,
            default_value: None,
        });
        proc.dependencies.insert(ObjectKey::new(&self.owner, "INVENTORY_LEDGER"));
        proc.dependencies.insert(ObjectKey::new(&self.owner, "PKG_FINANCE"));
        proc.ddl = Some(format!(
            "CREATE OR REPLACE PROCEDURE \"{}\".\"SP_MONTHLY_CLOSE\"(P_PERIOD_YM IN VARCHAR2) IS\nBEGIN\n    NULL;\nEND SP_MONTHLY_CLOSE;",
            self.owner
        ));

        self.schema.routines.insert(key, proc);
        self
    }

    /// Appends standard enterprise ERP indexes for tables.
    #[must_use]
    pub fn with_erp_indexes(mut self) -> Self {
        let ledger_table = ObjectKey::new(&self.owner, "INVENTORY_LEDGER");
        let products_table = ObjectKey::new(&self.owner, "PRODUCTS");

        // PK Index on INVENTORY_LEDGER
        let idx_pk_ledger_key = ObjectKey::new(&self.owner, "PK_INVENTORY_LEDGER");
        let mut idx_pk_ledger = Index::new(idx_pk_ledger_key.clone(), ledger_table.clone(), "NORMAL", true);
        idx_pk_ledger.columns.push(IndexColumn::new("LEDGER_ID", 1, "ASC"));
        idx_pk_ledger.ddl = Some(format!(
            "CREATE UNIQUE INDEX \"{}\".\"PK_INVENTORY_LEDGER\" ON \"{}\".\"INVENTORY_LEDGER\" (\"LEDGER_ID\") TABLESPACE \"APP_DATA\";",
            self.owner, self.owner
        ));
        self.schema.indexes.insert(idx_pk_ledger_key, idx_pk_ledger);

        // Composite Index on INVENTORY_LEDGER (PRODUCT_CODE, MOVEMENT_DATE)
        let idx_ledger_prod_dt_key = ObjectKey::new(&self.owner, "IDX_LEDGER_PROD_DT");
        let mut idx_ledger_prod_dt = Index::new(idx_ledger_prod_dt_key.clone(), ledger_table, "NORMAL", false);
        idx_ledger_prod_dt.columns.push(IndexColumn::new("PRODUCT_CODE", 1, "ASC"));
        idx_ledger_prod_dt.columns.push(IndexColumn::new("MOVEMENT_DATE", 2, "DESC"));
        idx_ledger_prod_dt.ddl = Some(format!(
            "CREATE INDEX \"{}\".\"IDX_LEDGER_PROD_DT\" ON \"{}\".\"INVENTORY_LEDGER\" (\"PRODUCT_CODE\", \"MOVEMENT_DATE\" DESC) TABLESPACE \"APP_DATA\";",
            self.owner, self.owner
        ));
        self.schema.indexes.insert(idx_ledger_prod_dt_key, idx_ledger_prod_dt);

        // PK Index on PRODUCTS
        let idx_pk_products_key = ObjectKey::new(&self.owner, "PK_PRODUCTS");
        let mut idx_pk_products = Index::new(idx_pk_products_key.clone(), products_table.clone(), "NORMAL", true);
        idx_pk_products.columns.push(IndexColumn::new("PRODUCT_CODE", 1, "ASC"));
        idx_pk_products.ddl = Some(format!(
            "CREATE UNIQUE INDEX \"{}\".\"PK_PRODUCTS\" ON \"{}\".\"PRODUCTS\" (\"PRODUCT_CODE\") TABLESPACE \"APP_DATA\";",
            self.owner, self.owner
        ));
        self.schema.indexes.insert(idx_pk_products_key, idx_pk_products);

        // Normal Index on PRODUCTS (DESCRIPTION)
        let idx_products_desc_key = ObjectKey::new(&self.owner, "IDX_PRODUCTS_DESC");
        let mut idx_products_desc = Index::new(idx_products_desc_key.clone(), products_table, "NORMAL", false);
        idx_products_desc.columns.push(IndexColumn::new("DESCRIPTION", 1, "ASC"));
        idx_products_desc.ddl = Some(format!(
            "CREATE INDEX \"{}\".\"IDX_PRODUCTS_DESC\" ON \"{}\".\"PRODUCTS\" (\"DESCRIPTION\") TABLESPACE \"APP_DATA\";",
            self.owner, self.owner
        ));
        self.schema.indexes.insert(idx_products_desc_key, idx_products_desc);

        self
    }

    /// Convenience method adding all comprehensive enterprise ERP objects.
    #[must_use]
    pub fn with_all_standard_erp_objects(self) -> Self {
        self.with_table_products()
            .with_table_inventory_ledger()
            .with_view_inventory_summary()
            .with_pkg_finance()
            .with_trg_ledger_audit()
            .with_syn_products()
            .with_routine_fn_calc_balance()
            .with_routine_sp_monthly_close()
            .with_erp_indexes()
    }

    /// Builds and returns the populated `SchemaModel` AST.
    #[must_use]
    pub fn build(self) -> SchemaModel {
        self.schema
    }
}

/// Convenience factory creating a pre-configured enterprise ERP mock schema AST.
#[must_use]
pub fn mock_erp_schema() -> SchemaModel {
    MockErpSchemaBuilder::new("ERP")
        .with_all_standard_erp_objects()
        .build()
}

// -----------------------------------------------------------------------------
// Offline Relationship Graph Synthesizer
// -----------------------------------------------------------------------------

/// Runs the relationship graph synthesizer against an in-memory `SchemaModel` AST,
/// resolving all directed physical database dependencies in-place without Oracle.
///
/// Ref: SRS.md §12, FRD.md §2 UC-06.
pub fn synthesize_relationships(schema: &mut SchemaModel) -> usize {
    let graph = RelationshipGraph::resolve_model(schema);
    graph.edges().count()
}

// -----------------------------------------------------------------------------
// Offline Filesystem Renderer
// -----------------------------------------------------------------------------

/// Executes the complete deterministic filesystem renderer for a `SchemaModel` AST
/// into the designated target directory without requiring an active Oracle connection.
///
/// Complies with SRS.md §4.1, §13 and FRD.md §8, §9, §10, §18.
pub fn execute_offline_render(
    schema: &SchemaModel,
    target_dir: impl AsRef<Path>,
) -> Result<OfflineExecutionResult> {
    let root_path = target_dir.as_ref().to_path_buf();
    fs::create_dir_all(&root_path)
        .with_context(|| format!("Failed to create root directory at {}", root_path.display()))?;

    // Determine canonical schema root directory
    let schema_dir = if root_path.file_name().and_then(|n| n.to_str()) == Some("schema") {
        root_path.clone()
    } else {
        root_path.join("schema")
    };
    fs::create_dir_all(&schema_dir)
        .with_context(|| format!("Failed to create schema directory at {}", schema_dir.display()))?;

    // 1. Prepare schema with synthesized physical relationships
    let mut render_schema = schema.clone();
    let relationships_synthesized = synthesize_relationships(&mut render_schema);

    // 2. Render all object families, README, SQL, and atomic relationship Markdown
    let _render_summary = render_schema_model_to_dir(&render_schema, &schema_dir)
        .map_err(|e| anyhow::anyhow!("Schema rendering failed: {:?}", e))?;

    // 3. Scan generated hierarchy deterministically
    let mut files_created = BTreeSet::new();
    let mut total_bytes = 0u64;

    fn walk_directory(
        dir: &Path,
        root: &Path,
        files: &mut BTreeSet<PathBuf>,
        total_bytes: &mut u64,
    ) -> Result<()> {
        if !dir.is_dir() {
            return Ok(());
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                walk_directory(&path, root, files, total_bytes)?;
            } else if path.is_file() {
                let metadata = entry.metadata()?;
                *total_bytes += metadata.len();
                if let Ok(rel) = path.strip_prefix(root) {
                    files.insert(rel.to_path_buf());
                } else {
                    files.insert(path);
                }
            }
        }
        Ok(())
    }

    walk_directory(&root_path, &root_path, &mut files_created, &mut total_bytes)
        .context("Failed walking rendered files tree")?;

    Ok(OfflineExecutionResult {
        root_dir: root_path,
        schema_dir,
        files_created,
        total_bytes_written: total_bytes,
        object_counts: render_schema.object_counts(),
        relationships_synthesized,
    })
}

// -----------------------------------------------------------------------------
// Bit-for-Bit Deterministic Verification Runner
// -----------------------------------------------------------------------------

/// Performs bit-for-bit structural validation over rendered files, verifying
/// file layout, Unix LF line endings, standard headers, package spec/body separation,
/// and relationship markdown documents according to SRS.md §22 and FRD.md §18.
pub fn verify_rendered_schema(
    result: &OfflineExecutionResult,
    expected_schema: &SchemaModel,
) -> Result<VerificationReport> {
    let mut report = VerificationReport {
        total_files: result.files_created.len(),
        has_readme: false,
        sql_files_count: 0,
        md_files_count: 0,
        relationship_files_count: 0,
        all_unix_lf: true,
        headers_valid: true,
        spec_body_separated: true,
        errors: Vec::new(),
    };

    let schema_dir = &result.schema_dir;

    // 1. Verify top-level `schema/README.md`
    let readme_path = schema_dir.join("README.md");
    if !readme_path.is_file() {
        report.errors.push("Missing top-level schema/README.md".to_string());
    } else {
        report.has_readme = true;
        let readme_content = fs::read_to_string(&readme_path)
            .context("Failed to read schema/README.md")?;
        if !readme_content.contains("# Oracle Schema") {
            report.errors.push("README.md is missing '# Oracle Schema' top header".to_string());
        }
        if !readme_content.contains("## Objects") {
            report.errors.push("README.md is missing '## Objects' summary section".to_string());
        }
    }

    // 2. Verify all generated files for Unix LF line endings and headers
    for rel_path in &result.files_created {
        let abs_path = result.root_dir.join(rel_path);
        if !abs_path.is_file() {
            continue;
        }

        let raw_bytes = fs::read(&abs_path)
            .with_context(|| format!("Failed to read file for verification: {}", abs_path.display()))?;

        // Strict LF check: zero carriage returns allowed
        if raw_bytes.contains(&b'\r') {
            report.all_unix_lf = false;
            report.errors.push(format!(
                "File {} contains Windows CRLF line endings instead of strict Unix LF",
                rel_path.display()
            ));
        }

        let content = String::from_utf8_lossy(&raw_bytes);

        if rel_path.extension().and_then(|e| e.to_str()) == Some("sql") {
            report.sql_files_count += 1;
            // Check standard oradoc SQL header per FRD §8.1
            if !content.starts_with("-- Generated by oradoc") {
                report.headers_valid = false;
                report.errors.push(format!(
                    "SQL file {} is missing standard '-- Generated by oradoc' header",
                    rel_path.display()
                ));
            }
            if !content.contains("-- Source:") {
                report.headers_valid = false;
                report.errors.push(format!(
                    "SQL file {} is missing '-- Source:' in header",
                    rel_path.display()
                ));
            }
            if !content.contains("-- Object type:") {
                report.headers_valid = false;
                report.errors.push(format!(
                    "SQL file {} is missing '-- Object type:' in header",
                    rel_path.display()
                ));
            }
        } else if rel_path.extension().and_then(|e| e.to_str()) == Some("md") {
            report.md_files_count += 1;
            if rel_path.to_string_lossy().contains("relationships") {
                report.relationship_files_count += 1;
                if !content.contains("# Relationship:") {
                    report.errors.push(format!(
                        "Relationship doc {} lacks '# Relationship:' header",
                        rel_path.display()
                    ));
                }
            }
        }
    }

    // 3. Verify Table artifacts
    for (key, table) in &expected_schema.tables {
        let table_dir = schema_dir.join("tables").join(&key.name);
        let sql_file = table_dir.join("table.sql");
        let md_file = table_dir.join("table.md");

        if !sql_file.is_file() {
            report.errors.push(format!("Missing table.sql for table {}", key));
        }
        if !md_file.is_file() {
            report.errors.push(format!("Missing table.md for table {}", key));
        } else {
            let md = fs::read_to_string(&md_file).unwrap_or_default();
            for heading in &["# ", "## Description", "## Columns", "## Constraints", "## Indexes", "## Triggers", "## Relationships", "## DDL"] {
                if !md.contains(heading) {
                    report.errors.push(format!("table.md for {} is missing required section '{}'", key, heading));
                }
            }
        }

        // Verify foreign key relationship files
        for fk in table.foreign_keys() {
            if let Some(r_table) = &fk.r_table_key {
                let rel_doc = table_dir.join("relationships").join(format!("{}.md", r_table.name));
                if !rel_doc.is_file() {
                    report.errors.push(format!(
                        "Missing relationship doc for foreign key {} -> {} at {}",
                        key, r_table, rel_doc.display()
                    ));
                }
            }
        }
    }

    // 4. Verify View artifacts
    for (key, _) in &expected_schema.views {
        let view_dir = schema_dir.join("views").join(&key.name);
        if !view_dir.join("view.sql").is_file() {
            report.errors.push(format!("Missing view.sql for view {}", key));
        }
        if !view_dir.join("view.md").is_file() {
            report.errors.push(format!("Missing view.md for view {}", key));
        }
    }

    // 5. Verify Package spec/body separation
    for (key, pkg) in &expected_schema.packages {
        let pkg_dir = schema_dir.join("packages").join(&key.name);
        let spec_sql = pkg_dir.join("spec.sql");
        let body_sql = pkg_dir.join("body.sql");
        let pkg_md = pkg_dir.join("package.md");

        if pkg.spec_ddl.is_some() && !spec_sql.is_file() {
            report.spec_body_separated = false;
            report.errors.push(format!("Missing spec.sql for package {}", key));
        }
        if pkg.body_ddl.is_some() && !body_sql.is_file() {
            report.spec_body_separated = false;
            report.errors.push(format!("Missing body.sql for package {}", key));
        }
        if !pkg_md.is_file() {
            report.errors.push(format!("Missing package.md for package {}", key));
        }
    }

    // 6. Verify Trigger artifacts
    for (key, _) in &expected_schema.triggers {
        let trg_dir = schema_dir.join("triggers").join(&key.name);
        if !trg_dir.join("trigger.sql").is_file() {
            report.errors.push(format!("Missing trigger.sql for trigger {}", key));
        }
        if !trg_dir.join("trigger.md").is_file() {
            report.errors.push(format!("Missing trigger.md for trigger {}", key));
        }
    }

    // 7. Verify Synonym artifacts
    for (key, _) in &expected_schema.synonyms {
        let syn_dir = schema_dir.join("synonyms").join(&key.name);
        if !syn_dir.join("synonym.sql").is_file() {
            report.errors.push(format!("Missing synonym.sql for synonym {}", key));
        }
        if !syn_dir.join("synonym.md").is_file() {
            report.errors.push(format!("Missing synonym.md for synonym {}", key));
        }
    }

    // 8. Verify Routine artifacts
    for (key, routine) in &expected_schema.routines {
        let folder = match routine.routine_type {
            RoutineType::Function => "functions",
            RoutineType::Procedure => "procedures",
        };
        let file_prefix = match routine.routine_type {
            RoutineType::Function => "function",
            RoutineType::Procedure => "procedure",
        };
        let r_dir = schema_dir.join(folder).join(&key.name);
        if !r_dir.join(format!("{}.sql", file_prefix)).is_file() {
            report.errors.push(format!("Missing {}.sql for routine {}", file_prefix, key));
        }
        if !r_dir.join(format!("{}.md", file_prefix)).is_file() {
            report.errors.push(format!("Missing {}.md for routine {}", file_prefix, key));
        }
    }

    Ok(report)
}

/// Offline test runner orchestrating end-to-end AST simulation, relationship synthesis,
/// filesystem rendering into a temporary directory, and bit-for-bit file verification.
///
/// Guaranteed zero Oracle network connectivity.
pub fn run_offline_test_suite(
    schema: Option<SchemaModel>,
) -> Result<(tempfile::TempDir, OfflineExecutionResult, VerificationReport)> {
    let schema_ast = schema.unwrap_or_else(mock_erp_schema);
    let temp_dir = tempfile::tempdir().context("Failed to create temporary directory for test suite")?;

    let result = execute_offline_render(&schema_ast, temp_dir.path())
        .context("Failed executing offline render")?;

    let report = verify_rendered_schema(&result, &schema_ast)
        .context("Failed verifying rendered schema")?;

    if !report.is_valid() {
        bail!(
            "Offline verification failed with {} errors: {:#?}",
            report.errors.len(),
            report.errors
        );
    }

    Ok((temp_dir, result, report))
}

// -----------------------------------------------------------------------------
// Sample Offline Fixture Assets
// -----------------------------------------------------------------------------

/// Returns the formatted JSON fixture string for the standard mock enterprise ERP schema.
#[must_use]
pub fn sample_erp_schema_json() -> String {
    let schema = mock_erp_schema();
    serialize_schema_json(&schema).unwrap_or_default()
}

/// Returns the formatted TOML fixture string for the standard mock enterprise ERP schema.
#[must_use]
pub fn sample_erp_schema_toml() -> String {
    let schema = mock_erp_schema();
    serialize_schema_toml(&schema).unwrap_or_default()
}

// -----------------------------------------------------------------------------
// Unit Tests
// -----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::PhysicalRelationType;

    #[test]
    fn test_schema_json_roundtrip() {
        let schema = mock_erp_schema();
        let json_str = serialize_schema_json(&schema).expect("JSON serialization must succeed");
        assert!(json_str.contains("INVENTORY_LEDGER"));
        assert!(json_str.contains("PKG_FINANCE"));

        let deserialized = deserialize_schema_json(&json_str)
            .expect("JSON deserialization must succeed");
        assert_eq!(schema.total_objects(), deserialized.total_objects());
        assert_eq!(schema.tables.len(), deserialized.tables.len());
        assert_eq!(schema.packages.len(), deserialized.packages.len());
    }

    #[test]
    fn test_schema_toml_roundtrip() {
        let schema = mock_erp_schema();
        let toml_str = serialize_schema_toml(&schema).expect("TOML serialization must succeed");
        assert!(toml_str.contains("INVENTORY_LEDGER"));
        assert!(toml_str.contains("PKG_FINANCE"));

        let deserialized = deserialize_schema_toml(&toml_str)
            .expect("TOML deserialization must succeed");
        assert_eq!(schema.total_objects(), deserialized.total_objects());
        assert_eq!(schema.tables.len(), deserialized.tables.len());
    }

    #[test]
    fn test_mock_erp_schema_factory_structure() {
        let schema = mock_erp_schema();
        assert_eq!(schema.tables.len(), 2);
        assert_eq!(schema.views.len(), 1);
        assert_eq!(schema.packages.len(), 1);
        assert_eq!(schema.triggers.len(), 1);
        assert_eq!(schema.synonyms.len(), 1);
        assert_eq!(schema.routines.len(), 2);
        assert_eq!(schema.indexes.len(), 4);

        let ledger_key = ObjectKey::new("ERP", "INVENTORY_LEDGER");
        let ledger = schema.tables.get(&ledger_key).expect("INVENTORY_LEDGER must exist");
        assert_eq!(ledger.columns.len(), 9);
        assert!(ledger.primary_key().is_some());
        assert_eq!(ledger.foreign_keys().count(), 1);

        let pkg_key = ObjectKey::new("ERP", "PKG_FINANCE");
        let pkg = schema.packages.get(&pkg_key).expect("PKG_FINANCE must exist");
        assert!(pkg.spec_ddl.is_some());
        assert!(pkg.body_ddl.is_some());
        assert_eq!(pkg.subprograms.len(), 2);
    }

    #[test]
    fn test_relationship_synthesizer_resolution() {
        let mut schema = mock_erp_schema();
        let count = synthesize_relationships(&mut schema);
        assert!(count > 0, "Synthesizer must discover relationships");

        // INVENTORY_LEDGER -> PRODUCTS foreign key relationship must be present
        let ledger_to_products_fk = schema.relationships.iter().any(|r| {
            r.source.name == "INVENTORY_LEDGER"
                && r.target.name == "PRODUCTS"
                && r.rel_type == PhysicalRelationType::ForeignKey
        });
        assert!(ledger_to_products_fk, "Foreign key INVENTORY_LEDGER -> PRODUCTS must be synthesized");

        // TRG_LEDGER_AUDIT -> INVENTORY_LEDGER trigger relationship must be present
        let trg_rel = schema.relationships.iter().any(|r| {
            r.source.name == "TRG_LEDGER_AUDIT"
                && r.target.name == "INVENTORY_LEDGER"
                && r.rel_type == PhysicalRelationType::TriggerToTable
        });
        assert!(trg_rel, "Trigger relationship must be synthesized");

        // SYN_PRODUCTS -> PRODUCTS synonym relationship must be present
        let syn_rel = schema.relationships.iter().any(|r| {
            r.source.name == "SYN_PRODUCTS"
                && r.target.name == "PRODUCTS"
                && r.rel_type == PhysicalRelationType::PointsTo
        });
        assert!(syn_rel, "Synonym relationship must be synthesized");
    }

    #[test]
    fn test_offline_render_and_verification_runner() {
        let (_tmp, result, report) = run_offline_test_suite(None)
            .expect("Offline simulation test suite must succeed");

        assert!(report.is_valid(), "Report errors: {:?}", report.errors);
        assert!(report.has_readme);
        assert!(report.all_unix_lf);
        assert!(report.headers_valid);
        assert!(report.spec_body_separated);
        assert!(result.total_bytes_written > 1000);
        assert!(result.files_created.len() >= 15);
    }

    #[test]
    fn test_file_persistence_json_and_toml() {
        let temp = tempfile::tempdir().expect("create tempdir");
        let json_file = temp.path().join("schema.json");
        let toml_file = temp.path().join("schema.toml");

        let schema = mock_erp_schema();
        save_schema_json_file(&schema, &json_file).expect("save json file");
        save_schema_toml_file(&schema, &toml_file).expect("save toml file");

        let loaded_json = load_schema_json_file(&json_file).expect("load json file");
        let loaded_toml = load_schema_toml_file(&toml_file).expect("load toml file");

        assert_eq!(schema.total_objects(), loaded_json.total_objects());
        assert_eq!(schema.total_objects(), loaded_toml.total_objects());
    }
}
