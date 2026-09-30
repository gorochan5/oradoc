# Terminal Progress and File Logging Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Separate tracing file logs from indicatif terminal feedback and provide detailed, stable progress for every major pipeline stage and concurrent DDL extraction.

**Architecture:** Keep tracing as the structured, redacted, non-blocking file diagnostic channel. Add a dedicated `progress` module that owns `MultiProgress`, styles, stage lifecycle, object labels, and terminal-safe status messages; make the orchestrator call it explicitly while repository/database code remains tracing-only.

**Tech Stack:** Rust 2024, `tracing`, `tracing-subscriber`, `tracing-appender`, `indicatif`, Tokio, Cargo tests.

**Spec:** `docs/superpowers/specs/2026-09-30-terminal-progress-and-file-logging-design.md`

## Global Constraints

- Keep the current Rust edition and dependency versions unless implementation requires a justified change.
- Preserve non-blocking file logging and the existing rolling policies.
- Preserve sensitive-data redaction for file records.
- Preserve pipeline stages, extraction concurrency, summary accounting, exit codes, and generated artifacts.
- Do not add a second logging framework or make repository layers depend on indicatif.

## Review Focus

- Tracing records must not appear on the terminal after telemetry initialization; pin this with the telemetry integration test.
- A failed terminal presenter must not change pipeline behavior; pin this with a no-op/fallback presenter test or explicit constructor behavior.
- Concurrent DDL updates must identify the object without creating an unbounded permanent line; pin this with progress formatting/update tests.
- Empty and very large totals must format without invalid percentages, rates, or ETA; pin this with formatter tests.
- Redaction must remain active in file formatting; retain and run the existing sensitive-value tests.

---

### Task 1: Extract and test terminal progress presentation

**Files:**
- Create: `src/progress.rs`
- Modify: `src/lib.rs`
- Test: `src/progress.rs` unit tests

**Interfaces:**
- Produces `ProgressPresenter::new(multi_progress: indicatif::MultiProgress) -> Self`.
- Produces stage methods for spinner lifecycle and persistent success/failure messages.
- Produces `ProgressPresenter::start_ddl(total: u64) -> DdlProgress` and `DdlProgress::update(object: &DiscoveredObject, completed: u64, outcome: DdlOutcome)`-equivalent terminal updates; use the existing object model types and keep formatting helpers independently testable.
- Produces formatting helpers whose tests cover `OWNER.TYPE NAME`, counts, rate, and ETA text.

- [ ] **Step 1: Write failing unit tests** for object labels, zero/large totals, stage messages, and DDL status formatting.
- [ ] **Step 2: Run `cargo test progress`** and verify the tests fail because the progress module/API is absent.
- [ ] **Step 3: Implement the presenter and formatting helpers** using only indicatif and domain display data; keep terminal rendering free of tracing and database dependencies.
- [ ] **Step 4: Run `cargo test progress`** and verify all progress tests pass.
- [ ] **Step 5: Run `cargo fmt --check`** and commit the focused progress module.

### Task 2: Make telemetry file-only and preserve redaction

**Files:**
- Modify: `src/telemetry.rs`
- Modify: `src/orchestrator.rs`
- Test: `tests/telemetry_test.rs`

**Interfaces:**
- `TelemetryGuard` continues exposing the standalone `MultiProgress` needed by the presenter and retains the worker guard lifetime.
- `init_telemetry` installs the file layer only; console configuration remains compatible but no tracing console layer is constructed.

- [ ] **Step 1: Add a failing telemetry test** asserting initialization does not configure a console tracing layer while the file layer remains enabled and redaction still works.
- [ ] **Step 2: Run the focused telemetry test** and verify it fails against the current console-layer implementation.
- [ ] **Step 3: Remove the tracing console layer and update telemetry comments/errors** so file logging remains non-blocking, rolling, filtered, and redacted.
- [ ] **Step 4: Run `cargo test --test telemetry_test`** and verify all telemetry tests pass.
- [ ] **Step 5: Commit the telemetry boundary change.**

### Task 3: Integrate stage and metadata progress in the orchestrator

**Files:**
- Modify: `src/orchestrator.rs`
- Modify: `src/lib.rs` if module wiring or public exports require it

**Interfaces:**
- Consumes `TelemetryGuard::multi_progress` and `ProgressPresenter` from Task 1.
- Replaces direct spinner construction and normal-path `eprintln!`/console tracing with presenter stage operations.

- [ ] **Step 1: Add/adjust integration-facing tests or presenter call seams** for startup, pool initialization, discovery, filtering, metadata-family completion, dependency loading, and rendering messages.
- [ ] **Step 2: Run the focused tests** and verify the expected new terminal contract fails or is unimplemented.
- [ ] **Step 3: Initialize the presenter after telemetry, show the application header, and migrate each existing stage spinner** to the presenter while preserving all return values, error accounting, and exit codes.
- [ ] **Step 4: Ensure fatal and recoverable errors call presenter failure methods and still call `tracing::error!`** with the existing structured details.
- [ ] **Step 5: Run `cargo test`** and verify the full suite passes.
- [ ] **Step 6: Commit the stage integration.**

### Task 4: Integrate object-aware concurrent DDL progress

**Files:**
- Modify: `src/orchestrator.rs`
- Modify: `src/progress.rs` if update APIs need completion details

**Interfaces:**
- DDL result processing calls the progress API with the completed object, success/failure outcome, and aggregate count.
- The aggregate bar reports completed/total, percentage, rate, ETA, and current object; failure details remain in tracing while the terminal gets one concise failure indication.

- [ ] **Step 1: Add failing tests** for successful and failed object update formatting, including package/object-type labels and concurrent completion ordering.
- [ ] **Step 2: Run the focused progress tests** and verify the new assertions fail.
- [ ] **Step 3: Update the join-result loop** to report object identity and outcome through `DdlProgress`, without changing schema-model mutation or summary accounting.
- [ ] **Step 4: Run `cargo test`** and verify all tests pass.
- [ ] **Step 5: Run `cargo clippy --all-targets --all-features -- -D warnings`** and resolve only issues caused by this change.
- [ ] **Step 6: Commit the DDL progress integration.**

### Task 5: Final verification and handoff

**Files:**
- Modify only files required by verification fixes.

- [ ] **Step 1: Run `cargo fmt --check`.**
- [ ] **Step 2: Run `cargo test`.**
- [ ] **Step 3: Run `cargo clippy --all-targets --all-features -- -D warnings`.**
- [ ] **Step 4: Review the diff for console tracing, duplicate progress output, sensitive values, and accidental pipeline changes.**
- [ ] **Step 5: Report exact verification results and any environment limitations.**
