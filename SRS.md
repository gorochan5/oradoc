# ORADOC — Software Requirements Specification (SRS)

**Version:** 1.0  
**Status:** Draft / Baseline  
**Product:** `oradoc`

---

## 1. Purpose

This specification defines the functional, architectural, non-functional, data, configuration, and operational requirements for `oradoc`.

`oradoc` is an asynchronous, multithreaded Rust service that connects to Oracle, extracts schema metadata and DDL, resolves structural relationships, and generates a deterministic filesystem representation optimized for consumption by AI agents.

---

## 2. Technology Baseline

The intended implementation language is Rust.

Primary crates and runtime components:

- `tokio` — asynchronous runtime and concurrency.
- `sibyl` — Oracle OCI access and session pooling.
- `serde` — configuration and model serialization/deserialization.
- `toml` — TOML configuration parsing.
- `anyhow` — application-level error propagation and contextual errors.
- `tracing` — structured application logging.
- `tracing-subscriber` — log formatting and filtering.
- `tracing-appender` — non-blocking file logging.
- `nu-ansi-term` — terminal log colouring.

A global configuration object and a global Oracle session pool are intended to be held in `OnceLock`.

---

## 3. System Context

```text
                    ┌──────────────────┐
                    │  Oracle Database  │
                    └────────┬─────────┘
                             │ OCI
                             ▼
                    ┌──────────────────┐
                    │    oradoc        │
                    │                  │
                    │  extractor       │
                    │  relationship    │
                    │  builder         │
                    │  renderer        │
                    └────────┬─────────┘
                             │
                ┌────────────┴────────────┐
                ▼                         ▼
          generated SQL             generated Markdown
                │                         │
                └────────────┬────────────┘
                             ▼
                    AI knowledge base
```

---

## 4. Architectural Principles

### 4.1 Extract before render

Oracle metadata must first be transformed into an internal representation. Rendering should not contain Oracle-query logic.

### 4.2 Raw facts and semantic interpretation are separate

`oradoc` is authoritative for structural extraction. It should not invent business meaning.

### 4.3 Generation is deterministic

The same Oracle metadata and configuration should yield the same logical filesystem structure.

### 4.4 Concurrency is bounded

Parallelism is encouraged, but concurrent Oracle work must be bounded by the configured session pool.

### 4.5 Failures are contextual

Database and filesystem errors must identify the operation, object, and relevant Oracle context whenever available.

---

## 5. Configuration

The intended user-facing configuration file is:

```text
oradoc.toml
```

Target configuration shape:

```toml
[credentials]
user = "scott"
password = "scott"
host = "0.0.0.0"
port = 1521
sid = "xe"

[configuration]
get_tables = true
get_views = true
get_functions = true
get_procedures = true
get_packages = true
get_indexes = true
get_triggers = true
get_synonyms = true

[filter]
include = ["", ""]
exclude = ["", ""]
```

### 5.1 Configuration semantics

`[credentials]`

Defines Oracle connection information.

`[configuration]`

Enables or disables extraction by object family.

`[filter]`

Applies generic include/exclude rules independently of object type.

Recommended interpretation:

- `include` defines patterns permitted for extraction.
- `exclude` defines patterns explicitly rejected.
- Exclusions take precedence over inclusions.
- Filtering is object-type agnostic.
- Matching should support stable names such as object names and fully-qualified names.

The exact glob/regex matching syntax is an implementation detail and should be documented by the final CLI/help output.

---

## 6. Global State

### 6.1 Configuration

A process-wide immutable configuration is required.

Conceptually:

```rust
static CONFIG: OnceLock<Config> = OnceLock::new();
```

`config::init()` loads and validates `oradoc.toml`.

`config::get()` returns:

```rust
&'static Config
```

Calling `get()` before initialization is a programming error.

Repeated initialization must fail rather than overwrite an existing configuration.

### 6.2 Oracle pool

The application uses a process-wide Oracle session pool.

Conceptually:

```rust
static ORACLE_POOL: OnceLock<SessionPool<'static>> = OnceLock::new();
```

The OCI environment is intentionally leaked so that the session pool can safely retain a `'static` environment lifetime for the duration of the process.

Pool initialization must occur before any repository/extraction operation.

---

## 7. Oracle Connection Requirements

The application shall:

1. Initialize the Oracle OCI environment.
2. Construct the Oracle connection descriptor from host, port, and SID.
3. Create a Sibyl `SessionPool`.
4. Expose the pool through a process-wide accessor.
5. Reuse pooled sessions across extraction tasks.
6. Prevent multiple pool initializations in the same process.

The configured pool bounds should be explicit in the implementation even if the initial TOML example omits them. Recommended fields:

```toml
pool_min = 1
pool_max = 5
```

The implementation must validate:

```text
pool_min <= pool_max
```

---

## 8. Object Families

The system shall support these extractable object families:

```text
TABLE
VIEW
FUNCTION
PROCEDURE
PACKAGE
INDEX
TRIGGER
SYNONYM
```

The system should also collect supporting metadata for:

```text
COLUMN
COMMENT
CONSTRAINT
DEPENDENCY
```

These supporting types are not necessarily represented as standalone top-level object directories; they enrich their owning objects.

---

## 9. Oracle Metadata Sources

The implementation should use `DBMS_METADATA` for raw DDL and Oracle data dictionary views for structured metadata.

Relevant data dictionary sources include:

```text
ALL_OBJECTS
ALL_TABLES
ALL_TAB_COLUMNS
ALL_TAB_COMMENTS
ALL_COL_COMMENTS
ALL_INDEXES
ALL_IND_COLUMNS
ALL_CONSTRAINTS
ALL_CONS_COLUMNS
ALL_TRIGGERS
ALL_VIEWS
ALL_SYNONYMS
ALL_DEPENDENCIES
ALL_SOURCE
```

The exact view set may be expanded when required by a supported object type.

---

## 10. DDL Requirements

The system shall preserve raw Oracle DDL.

Typical object extraction uses `DBMS_METADATA.GET_DDL`:

```sql
SELECT DBMS_METADATA.GET_DDL('TABLE', :name, :owner) FROM DUAL;
```

Equivalent calls must be used for:

```text
TABLE
VIEW
FUNCTION
PROCEDURE
PACKAGE_SPEC
PACKAGE_BODY
INDEX
TRIGGER
SYNONYM
```

Dependent metadata such as comments and constraints may be retrieved using `GET_DEPENDENT_DDL` or structured dictionary queries.

The generated raw SQL must not be replaced by an AI-generated reconstruction.

---

## 11. Internal Domain Model

The extractor should use an intermediate model rather than directly writing files from query results.

Conceptually:

```rust
Schema
├── objects
│   ├── tables
│   ├── views
│   ├── functions
│   ├── procedures
│   ├── packages
│   ├── indexes
│   ├── triggers
│   └── synonyms
├── relationships
└── glossary
```

Example:

```text
Table
├── owner
├── name
├── comment
├── columns[]
├── constraints[]
├── indexes[]
├── triggers[]
├── dependencies[]
└── ddl
```

Example relationship:

```text
Relationship
├── source
├── target
├── type
├── source_columns[]
├── target_columns[]
└── metadata
```

The intermediate representation permits rendering to multiple output formats later.

---

## 12. Relationship Model

The system shall distinguish physical database relationships from business relationships.

### Physical relationships

Examples:

```text
FOREIGN KEY
OBJECT DEPENDENCY
INDEX → TABLE
TRIGGER → TABLE
VIEW → TABLE
PROCEDURE → TABLE
FUNCTION → TABLE
PACKAGE → TABLE
SYNONYM → TARGET
```

These may be generated by `oradoc`.

### Business relationships

Examples:

```text
sales ↔ inventory
sales ↔ finance
products ↔ costs
```

These belong to the semantic knowledge base and must not be inferred solely from physical dependencies.

---

## 13. Output Layout

The generated schema namespace should follow this pattern:

```text
schema/
├── README.md
├── tables/
├── views/
├── functions/
├── procedures/
├── packages/
├── indexes/
├── triggers/
└── synonyms/
```

A table can be represented as:

```text
tables/
└── INVENTORY_LEDGER/
    ├── table.sql
    ├── table.md
    └── relationships/
        ├── PRODUCTS.md
        └── STOCK_MOVEMENTS.md
```

Equivalent object-specific layouts shall be used for other object families.

Packages must expose specification and body separately:

```text
packages/
└── PKG_FINANCE/
    ├── spec.sql
    ├── body.sql
    └── package.md
```

---

## 14. Generated Markdown

Structural Markdown must be factual and machine-readable.

A table document should contain, as applicable:

```text
# Object name

Owner
Object type
Description

Columns
Constraints
Indexes
Triggers
Dependencies
Referenced objects
Raw DDL location
```

Markdown must favour stable headings, concise tables, explicit names, and links to related objects.

---

## 15. README / Index Generation

The system should generate a top-level `schema/README.md` containing:

- object-family indexes;
- links to generated object documents;
- counts of extracted objects;
- optionally, extraction timestamp and source schema;
- links between related objects where practical.

This gives AI agents a low-cost entry point before they traverse individual documents.

---

## 16. File Ownership

Generated structural files must have an unambiguous ownership boundary.

Recommended principle:

```text
schema/ generated by oradoc
docs/ maintained/curated by humans and AI
projects/ maintained by developers/AI
```

`oradoc` must not overwrite semantic business documentation unless an explicit future feature defines such behaviour.

---

## 17. Concurrency Model

The application shall run on Tokio.

Independent extraction tasks should execute concurrently using async Rust.

The implementation must avoid unbounded spawning. Oracle concurrency must be bounded by the available session pool and an explicit task-management strategy.

A practical flow is:

```text
discover objects
    ↓
create extraction jobs
    ↓
bounded concurrent workers
    ↓
acquire pooled session
    ↓
query metadata / DDL
    ↓
release session
    ↓
render output
```

Filesystem rendering can be performed independently from other Oracle work where appropriate.

---

## 18. Logging

`tracing` shall be used for application logging.

Logs should include:

- startup;
- configuration loading;
- pool initialization;
- schema/object discovery;
- object extraction;
- file generation;
- failures;
- extraction summary.

Terminal output may use ANSI colours. File logs must disable ANSI sequences.

Non-blocking file logging is preferred.

---

## 19. Error Handling

`anyhow` shall be used for contextual propagation of application failures.

Errors should identify:

- operation;
- object type;
- object name;
- schema;
- Oracle operation, when relevant.

One failed object should not necessarily abort the entire extraction. Object-level failures should be logged and accumulated so that the final result can distinguish:

```text
successful
failed
skipped by filter
```

A fatal startup error, such as invalid configuration or inability to create the Oracle pool, should abort the process.

---

## 20. Security Requirements

The application must:

1. Avoid logging Oracle passwords.
2. Avoid writing credentials into generated documentation.
3. Avoid embedding passwords in DDL output.
4. Restrict filesystem writes to the configured output area.
5. Avoid executing extracted DDL.
6. Treat Oracle metadata as data to be read, not instructions to execute.

---

## 21. Determinism Requirements

For identical:

```text
database metadata
configuration
oradoc version
```

the generated logical content should be stable.

Collections should be ordered deterministically before rendering where Oracle result ordering is otherwise unspecified.

---

## 22. Testing Requirements

The project should provide:

### Unit tests

- TOML deserialization.
- Configuration validation.
- Filter matching.
- Path construction.
- Markdown rendering.
- Relationship construction.
- Identifier sanitization.

### Integration tests

- Oracle connectivity.
- Metadata queries.
- DDL extraction.
- Cross-object dependency extraction.
- Output generation against a test schema.

### Regression tests

Golden files should be considered for deterministic Markdown and SQL output.

---

## 23. CLI Expectations

A minimal initial command set can be:

```text
oradoc
oradoc --test
oradoc --config path\to\oradoc.toml
```

The implementation may evolve into subcommands such as:

```text
oradoc extract
oradoc test
```

without altering the extraction model.

---

## 24. Operational Flow

```text
START
  ↓
load oradoc.toml
  ↓
validate configuration
  ↓
initialize tracing
  ↓
initialize Oracle environment
  ↓
create session pool
  ↓
discover selected objects
  ↓
apply include/exclude filters
  ↓
extract metadata
  ↓
extract DDL
  ↓
construct relationships
  ↓
render SQL and Markdown
  ↓
write filesystem
  ↓
emit summary
  ↓
END
```

---

## 25. Completion Definition

Version 1.0 is complete when:

- all configured object families can be extracted;
- raw DDL is preserved;
- structural Markdown is generated;
- relationships are materialized;
- include/exclude filtering works consistently;
- extraction runs asynchronously with bounded concurrency;
- configuration and database initialization use process-wide immutable state;
- logs and errors are adequate to diagnose object-level failures;
- repeated extraction is deterministic;
- semantic documentation remains outside the extractor's ownership.
