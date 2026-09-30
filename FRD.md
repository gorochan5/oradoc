# ORADOC — Functional Requirements Document (FRD)

**Version:** 1.0  
**Status:** Draft / Baseline  
**Product:** `oradoc`

---

## 1. Functional Scope

`oradoc` shall connect to an Oracle database, inspect selected schema objects, extract metadata and DDL, build a structural relationship model, and generate an AI-oriented filesystem representation.

---

## 2. Use Cases

### UC-01 — Validate configuration

**Actor:** Operator

**Precondition:** `oradoc.toml` exists.

**Flow:**

1. Read TOML configuration.
2. Deserialize into Rust configuration structures.
3. Validate required values.
4. Validate pool constraints.
5. Report success or contextual failure.

**Result:** application can proceed only with valid configuration.

---

### UC-02 — Validate Oracle connectivity

**Actor:** Operator

**Flow:**

1. Initialize Oracle OCI environment.
2. Create session pool.
3. Acquire a session.
4. Optionally perform a lightweight metadata query.
5. Report result.

**Result:** operator can determine whether Oracle connectivity is functional without performing a full extraction.

---

### UC-03 — Discover database objects

**Actor:** Extraction engine

**Flow:**

1. Read enabled object families from `[configuration]`.
2. Query Oracle dictionary metadata.
3. Identify object names and owners.
4. Apply generic filters.
5. Produce extraction jobs.

---

### UC-04 — Extract raw DDL

**Actor:** Extraction engine

**Flow:**

1. Acquire a pooled Oracle session.
2. Execute the appropriate `DBMS_METADATA` operation.
3. Obtain the DDL as text.
4. Normalize only where deterministic formatting requires it.
5. Store the DDL in the internal model.
6. Render to `.sql`.

---

### UC-05 — Extract structural metadata

The system shall collect, where applicable:

```text
object name
owner
object type
status
description/comment
columns
column types
nullability
constraints
indexes
triggers
dependencies
referenced objects
source text
```

---

### UC-06 — Build relationships

The system shall derive structural relationships from Oracle metadata.

Examples:

```text
Table A
  └── FK → Table B

Index A
  └── belongs_to → Table A

Trigger A
  └── fires_on → Table A

View A
  └── depends_on → Table B

Procedure A
  └── depends_on → Table B

Function A
  └── depends_on → Table C

Package A
  └── depends_on → Table D

Synonym A
  └── points_to → Table E
```

The relationship engine shall preserve relationship type.

---

## 3. Supported Object Behaviour

### 3.1 Tables

For each selected table, generate:

```text
table.sql
table.md
relationships/
```

`table.sql` shall contain raw table DDL.

`table.md` should document:

- owner;
- table description;
- columns;
- column comments;
- constraints;
- indexes;
- triggers;
- dependencies;
- referenced objects.

---

### 3.2 Views

Generate:

```text
view.sql
view.md
relationships/
```

The Markdown should identify:

- view definition;
- source objects;
- columns;
- comments where available;
- dependency relationships.

---

### 3.3 Functions

Generate:

```text
function.sql
function.md
relationships/
```

The system should preserve the function definition and list structural dependencies.

---

### 3.4 Procedures

Generate:

```text
procedure.sql
procedure.md
relationships/
```

Dependencies shall be derived from Oracle dependency metadata when available.

---

### 3.5 Packages

Packages require specification/body separation:

```text
packages/
└── <PACKAGE>/
    ├── spec.sql
    ├── body.sql
    ├── package.md
    └── relationships/
```

The extractor shall treat package specification and body as distinct raw DDL artefacts while representing them as one logical package object.

---

### 3.6 Indexes

Generate:

```text
index.sql
index.md
relationships/
```

The document shall include:

- owning table;
- index type;
- indexed columns and order;
- uniqueness;
- relevant metadata;
- raw definition.

---

### 3.7 Triggers

Generate:

```text
trigger.sql
trigger.md
relationships/
```

The document should identify:

- owning/base object;
- triggering event;
- timing;
- trigger type;
- dependencies;
- raw definition.

---

### 3.8 Synonyms

Generate:

```text
synonym.sql
synonym.md
relationships/
```

The document should identify:

- owner;
- synonym name;
- target owner, if available;
- target object;
- public/private scope;
- raw definition.

---

## 4. Metadata Query Requirements

The implementation should centralize metadata queries rather than scatter SQL throughout business logic.

Suggested repository/query modules:

```text
repository/
├── schemas.rs
├── objects.rs
├── tables.rs
├── columns.rs
├── comments.rs
├── constraints.rs
├── indexes.rs
├── triggers.rs
├── dependencies.rs
├── views.rs
├── synonyms.rs
└── ddl.rs
```

This decomposition is illustrative rather than mandatory.

---

## 5. DDL Mapping

The DDL provider shall map logical object families to Oracle metadata types:

```text
Table          → GET_DDL('TABLE', ...)
View           → GET_DDL('VIEW', ...)
Function       → GET_DDL('FUNCTION', ...)
Procedure      → GET_DDL('PROCEDURE', ...)
Package Spec   → GET_DDL('PACKAGE_SPEC', ...)
Package Body   → GET_DDL('PACKAGE_BODY', ...)
Index          → GET_DDL('INDEX', ...)
Trigger        → GET_DDL('TRIGGER', ...)
Synonym        → GET_DDL('SYNONYM', ...)
```

For bulk dependent metadata, the implementation may use `GET_DEPENDENT_DDL` where advantageous.

Examples:

```sql
SELECT DBMS_METADATA.GET_DEPENDENT_DDL(
    'CONSTRAINT',
    :table_name,
    :owner
) FROM DUAL;
```

```sql
SELECT DBMS_METADATA.GET_DEPENDENT_DDL(
    'COMMENT',
    :table_name,
    :owner
) FROM DUAL;
```

---

## 6. Filtering

Filtering is object-type agnostic.

A filter operates on a stable object identity, such as:

```text
SCHEMA.OBJECT
```

and may optionally include object type in the internal matching key without making filter configuration object-family-specific.

Recommended semantics:

1. Discover object.
2. Build canonical identifier.
3. Test `exclude`.
4. If excluded, skip.
5. Otherwise evaluate `include`.
6. If no inclusion rule matches, skip when an inclusion list is explicitly configured.
7. Otherwise extract.

Exclusion must have precedence over inclusion.

Empty filter lists mean "no restriction".

---

## 7. Filesystem Naming

Oracle identifiers may contain characters that are unsuitable for direct filenames.

The renderer shall define a deterministic sanitization rule.

Minimum requirements:

- avoid path traversal;
- preserve case policy consistently;
- preserve object identity;
- avoid collisions;
- produce stable filenames.

Where Oracle objects use quoted identifiers, the sanitized path must not silently collapse distinct identifiers into the same output path.

A collision must be detected and reported rather than silently overwritten.

---

## 8. Rendering Rules

### 8.1 Raw SQL

Raw SQL files shall contain only extracted Oracle DDL plus any intentionally documented deterministic header.

Recommended convention:

```sql
-- Generated by oradoc
-- Source: OWNER.OBJECT
-- Object type: TABLE

<Oracle DDL>
```

The header may be omitted if byte-for-byte preservation is prioritized.

### 8.2 Structural Markdown

Generated `.md` files should use stable sections.

Example:

```markdown
# INVENTORY_LEDGER

## Description

<Oracle table comment>

## Columns

| Name | Type | Nullable | Comment |
|---|---|---|---|

## Constraints

...

## Indexes

...

## Triggers

...

## Relationships

...

## DDL

[inventory_ledger.sql](./inventory_ledger.sql)
```

Generated Markdown must not claim business intent that cannot be established from extracted metadata.

---

## 9. Relationship Document Format

A relationship document should be atomic and explicit.

Example:

```markdown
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
```

Dependency relationships for PL/SQL or views should use analogous fields.

---

## 10. Top-Level Index

The renderer shall create:

```text
schema/README.md
```

It shall include:

- extraction source;
- extraction date/time;
- object counts;
- links to object families;
- optionally, extraction status.

Example:

```markdown
# Oracle Schema

Source: ERP
Owner: MY_SCHEMA

## Objects

- Tables (42)
- Views (17)
- Functions (3)
- Procedures (8)
- Packages (5)
- Indexes (74)
- Triggers (11)
- Synonyms (9)
```

---

## 11. Extraction Orchestration

A recommended sequence is:

```text
1. initialize configuration
2. initialize logging
3. initialize Oracle pool
4. discover objects
5. filter objects
6. create extraction jobs
7. execute jobs concurrently
8. collect metadata
9. build relationship graph
10. render SQL
11. render Markdown
12. render README
13. report summary
```

The system should prefer extracting metadata in bulk where one query can efficiently serve multiple objects.

---

## 12. Concurrency Requirements

The service shall be asynchronous.

Independent extraction work should be parallelized.

The implementation should use bounded concurrency, for example:

```rust
tokio::task::JoinSet
```

or a bounded stream/work queue.

The number of active Oracle sessions should never exceed the configured pool capacity.

A task should acquire a session as late as practical and release it promptly after Oracle work is complete.

Rendering and filesystem operations should not unnecessarily hold an Oracle session.

---

## 13. Failure Behaviour

### Object-level failure

If one object fails:

1. Log the object identity.
2. Log the Oracle operation.
3. Record the failure.
4. Continue with independent objects.

### Initialization failure

If configuration, OCI environment, or pool initialization fails:

1. Log the failure.
2. Return a non-zero process status.
3. Do not begin extraction.

### Output failure

If a generated file cannot be written:

1. Log the exact path.
2. Record the object affected.
3. Continue where safe.
4. Return a failed extraction status if the final result is incomplete.

---

## 14. Extraction Summary

At completion, `oradoc` should report something analogous to:

```text
Extraction completed.

Tables:      42
Views:       17
Functions:    3
Procedures:   8
Packages:     5
Indexes:     74
Triggers:    11
Synonyms:     9

Extracted: 169
Skipped:    12
Failed:      2
```

The final process status should distinguish successful extraction from partial failure.

---

## 15. Logging Requirements

Recommended events:

```text
Loading configuration.
Configuration loaded.
Initializing Oracle environment.
Creating Oracle session pool.
Discovering objects.
Applying filters.
Extracting TABLE OWNER.FOO.
Extracting VIEW OWNER.BAR.
Generating OWNER.FOO/table.sql.
Generating OWNER.FOO/table.md.
Building relationships.
Extraction completed.
```

Fields should favour structured attributes:

```rust
info!(
    schema = owner,
    object = name,
    object_type = "TABLE",
    "Extracting object"
);
```

Passwords must never appear in logs.

---

## 16. Configuration Tests

The configuration module shall test:

- valid configuration;
- missing required fields;
- empty user;
- empty password;
- empty host;
- invalid port;
- invalid SID;
- invalid pool bounds;
- default values;
- filter deserialization;
- object configuration flags.

---

## 17. Repository Tests

Repository/Oracle integration tests shall verify:

- object discovery;
- table discovery;
- column discovery;
- comments;
- constraint discovery;
- index discovery;
- trigger discovery;
- dependency discovery;
- synonym discovery;
- DDL retrieval.

---

## 18. Renderer Tests

Renderer tests shall verify:

- deterministic paths;
- deterministic ordering;
- Markdown headings;
- SQL output;
- package spec/body separation;
- relationship links;
- escaping;
- quoted identifiers;
- filename collision detection.

Golden-file tests are recommended.

---

## 19. Example End-to-End Output

Given:

```text
MY_SCHEMA
  ├── INVENTORY_LEDGER
  ├── PRODUCTS
  ├── V_INVENTORY_SUMMARY
  ├── PKG_INVENTORY
  └── TRG_LEDGER_AUDIT
```

Output:

```text
schema/
├── README.md
├── tables/
│   ├── INVENTORY_LEDGER/
│   │   ├── table.sql
│   │   ├── table.md
│   │   └── relationships/
│   │       ├── PRODUCTS.md
│   │       └── V_INVENTORY_SUMMARY.md
│   └── PRODUCTS/
│       ├── table.sql
│       └── table.md
├── views/
│   └── V_INVENTORY_SUMMARY/
│       ├── view.sql
│       ├── view.md
│       └── relationships/
│           └── INVENTORY_LEDGER.md
├── packages/
│   └── PKG_INVENTORY/
│       ├── spec.sql
│       ├── body.sql
│       ├── package.md
│       └── relationships/
├── triggers/
│   └── TRG_LEDGER_AUDIT/
│       ├── trigger.sql
│       ├── trigger.md
│       └── relationships/
│           └── INVENTORY_LEDGER.md
└── ...
```

---

## 20. Agent-Oriented Requirements

The generated representation shall optimize retrieval and comprehension by AI agents.

Therefore:

1. Objects should have stable, predictable paths.
2. One object should not require reading an enormous monolithic schema file.
3. Raw DDL should be separate from prose.
4. Relationships should be explicit instead of requiring inference from SQL whenever possible.
5. Structural facts should be clearly separated from semantic interpretation.
6. Markdown headings should be consistent across object families.
7. Cross-links should use relative paths.
8. Object names should remain visible in filenames and document titles.
9. Generated content should be deterministic enough for version-control diffs.
10. The format should remain human-readable so humans can inspect the context without specialized tooling.

---

## 21. Non-goal of the Functional Layer

`oradoc` shall not decide business semantics merely from physical schema structure.

For example, a table named `SALES_ORDERS` may structurally depend on several tables, but `oradoc` should not independently assert business statements such as:

```text
"This table represents the legal sales document lifecycle."
```

unless that statement is explicitly present in Oracle comments or supplied through a separate semantic documentation process.

---

## 22. Future-Compatible Extensions

The functional model should permit later support for:

- multiple schemas;
- schema snapshots;
- incremental extraction;
- schema diff reports;
- JSON output;
- Mermaid/Graphviz relationship graphs;
- HTML documentation;
- semantic enrichment by external AI;
- repository-wide knowledge graph indexes;
- CLI subcommands;
- configurable output roots;
- extraction manifests and checksums.

These extensions must not invalidate the base contract of deterministic structural extraction.
