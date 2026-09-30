# ORADOC — Business Requirements Document (BRD)

**Version:** 1.0  
**Status:** Draft / Baseline  
**Product:** `oradoc`  
**Purpose:** Automated Oracle schema documentation extraction for AI agents

---

## 1. Executive Summary

`oradoc` is a Rust-based service that connects to an Oracle Database, inspects the selected schemas and database objects, extracts authoritative structural metadata and raw DDL, and materializes that information as a deterministic filesystem hierarchy of SQL and Markdown files.

The primary business purpose is not human-oriented database documentation. `oradoc` exists to create a persistent, navigable context layer that AI agents can use when answering questions about the ERP database, its structures, dependencies, and implementation details.

The resulting repository is intended to complement an existing semantic knowledge base containing business rules, entities, glossary, data-quality rules, relationships, query catalogues, and concrete SQL projects.

The resulting architecture distinguishes between:

- **Structural truth:** extracted directly from Oracle.
- **Semantic/business knowledge:** curated or generated separately by AI and humans.
- **Concrete implementations:** existing query and project artefacts.

This distinction prevents inferred documentation from being confused with authoritative database metadata.

---

## 2. Business Problem

The current database knowledge base contains manually collected Oracle DDLs under `schema/`, while semantic documentation under `docs/` is produced and maintained with AI assistance.

The current extraction process has several weaknesses:

1. DDL collection is manual and therefore laborious.
2. The repository can drift from the actual Oracle schema.
3. Structural information is not consistently represented across all object types.
4. Relationships and dependencies require additional investigation by the agent.
5. AI agents may need to inspect large SQL files when a concise structural representation would suffice.
6. The database context is difficult to reproduce against another Oracle instance or after schema evolution.
7. There is no deterministic mechanism to regenerate the structural portion of the knowledge base.

---

## 3. Business Opportunity

Automating schema extraction creates a stable factual substrate for AI-assisted work.

An agent should be able to answer questions such as:

- Where is a particular business entity stored?
- Which tables and views are involved in a process?
- Which table owns a column?
- Which indexes exist on a table?
- Which triggers affect a table?
- Which procedures, functions, or packages depend on a table?
- What is the exact DDL of an object?
- Which objects reference another object?
- What comments and column descriptions exist in Oracle?
- How does the physical database structure relate to existing business documentation?

The tool therefore reduces context acquisition cost and improves the agent's ability to navigate an unfamiliar or evolving Oracle schema.

---

## 4. Business Objectives

### 4.1 Primary objective

Create a reproducible, deterministic, AI-oriented representation of an Oracle schema from the live database.

### 4.2 Secondary objectives

- Eliminate manual DDL collection.
- Preserve Oracle as the authoritative source for structural facts.
- Expose relationships and dependencies in a navigable form.
- Produce small, atomic documents that AI agents can retrieve selectively.
- Preserve raw DDL for exact technical inspection.
- Enable regeneration after schema changes.
- Make the resulting repository suitable for version control and diffing.
- Separate structural extraction from semantic interpretation.

---

## 5. Success Criteria

`oradoc` is successful when:

1. A configured Oracle schema can be extracted without manual object-by-object collection.
2. Generated files accurately represent the selected Oracle objects.
3. Re-running extraction against an unchanged database produces deterministic output.
4. Object relationships are discoverable without requiring the agent to infer them solely from raw DDL.
5. Generated SQL remains usable as source-of-truth reconstruction material.
6. Existing AI-oriented documentation can coexist with generated structural documentation without being overwritten.
7. Extraction can be constrained through generic include/exclude filters.
8. The system can process many objects concurrently while respecting Oracle connection-pool limits.
9. Failures are observable through structured logs and do not silently corrupt the generated repository.

---

## 6. Scope

### In scope

- Oracle connectivity.
- Oracle session pooling.
- Schema and object discovery.
- Extraction of tables.
- Extraction of views.
- Extraction of functions.
- Extraction of procedures.
- Extraction of packages.
- Extraction of indexes.
- Extraction of triggers.
- Extraction of synonyms.
- Extraction of comments.
- Extraction of columns.
- Extraction of constraints.
- Extraction of object dependencies and relationships.
- Raw DDL generation.
- Structural Markdown generation.
- Deterministic filesystem generation.
- Generic object filtering.
- Asynchronous and multithreaded execution.
- Logging and failure reporting.
- TOML-based configuration.

### Out of scope for the first version

- Automatic modification of the Oracle database.
- Schema migration.
- DDL execution against a target database.
- Automatic generation of business rules from first principles.
- Automatic replacement of human-curated semantic documentation.
- An LLM embedded inside `oradoc` as a mandatory runtime dependency.
- Oracle data extraction from table rows, except metadata necessary to describe structure.

---

## 7. Target Users

### Primary user

Developer, database engineer, IT manager, or AI-agent operator maintaining an AI knowledge base for an Oracle-backed ERP.

### Secondary users

- AI coding agents.
- AI research agents.
- Developers onboarding to the ERP.
- Database administrators.
- Analysts investigating schema structure.

---

## 8. Existing Knowledge Base Context

The current repository follows this conceptual structure:

```text
docs/
├── business-rules/
├── data-quality/
├── entities/
├── glossary/
├── query-catalog/
├── relationships/
└── templates/

projects/
└── <business_project>/

schema/
├── functions/
├── tables/
└── views/
```

`oradoc` is responsible primarily for automating and enriching the `schema/` layer.

The system must not conflate:

```text
schema/      = facts extracted from Oracle
docs/        = semantic/business knowledge
projects/    = concrete implementations and SQL
```

---

## 9. Business Principles

### 9.1 Oracle is authoritative for structural facts

If generated structural documentation conflicts with manual prose, Oracle metadata takes precedence for physical structure.

### 9.2 Semantic interpretation is distinct from extraction

An objective such as "this table stores the customer's commercial master record" is semantic knowledge and must not be presented as an Oracle fact unless such meaning is explicitly documented.

### 9.3 Generated content must be reproducible

Generated files should be deterministic enough to support source control and meaningful diffs.

### 9.4 Structure must be navigable by agents

The repository should favour atomic documents, stable paths, explicit relationships, and cross-references over monolithic schema dumps.

### 9.5 Exact DDL must remain available

AI agents sometimes need the exact database definition. Raw DDL must therefore coexist with concise structural summaries.

---

## 10. Business-Level Future Direction

The intended long-term model is:

```text
Oracle
   ↓
oradoc
   ↓
structural knowledge
   ↓
AI knowledge base
   ├── schema/
   ├── docs/
   └── projects/
   ↓
AI agents
```

The tool may later support automatic change detection, schema snapshots, graph generation, HTML documentation, and machine-readable exports without changing the core business purpose.

---

## 11. Risks and Mitigations

### Risk: schema drift

**Mitigation:** regenerate structural documentation directly from Oracle.

### Risk: AI hallucination

**Mitigation:** retain raw DDL and clearly separate generated structural metadata from inferred semantic documentation.

### Risk: excessive context size

**Mitigation:** use atomic files and relationship documents so agents can retrieve only the relevant context.

### Risk: extraction failures on large schemas

**Mitigation:** asynchronous execution, bounded session pooling, per-object error handling, and structured tracing.

### Risk: accidental overwriting of semantic documentation

**Mitigation:** confine generated output to a dedicated structural namespace and establish explicit ownership rules for generated versus curated files.
