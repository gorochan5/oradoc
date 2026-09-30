# Terminal Progress and File Logging Design

## Goal

Give oradoc a clean separation between operational logging and interactive terminal feedback:

- `tracing` writes structured diagnostics exclusively to the configured log file.
- `indicatif` owns all stdout/stderr progress and status presentation.
- The terminal gives users a stable, attractive view of the current pipeline stage, counts, rates, ETA, and active objects.

## Scope

This change covers telemetry initialization, pipeline stage reporting, metadata-stage status, concurrent DDL progress, rendering status, and tests for the new boundaries. It does not change extraction behavior, database queries, output formats, configuration semantics, or the file-log schema beyond removing console tracing output.

## Architecture

`telemetry.rs` will initialize only the non-blocking rolling tracing file layer. The telemetry guard will retain the file worker guard and expose a standalone `indicatif::MultiProgress`; it will not install an indicatif tracing layer or a tracing console layer.

A new progress presentation module will encapsulate terminal concerns. It will receive a `MultiProgress`, own consistent styles and message formatting, and expose stage and object-progress operations to the orchestrator. Repository and database modules will continue using `tracing` for diagnostics and will not gain terminal-output responsibilities.

The orchestrator will explicitly call the progress API at user-visible milestones. Tracing calls remain useful for detailed file diagnostics, while terminal updates remain concise and interactive-safe.

## Terminal behavior

The terminal presentation will:

- show an application header and clear stage-oriented status;
- use persistent completed lines for meaningful milestones, with success and failure symbols;
- keep active spinners/progress bars in-place through `MultiProgress`;
- show discovered, accepted, skipped, and extracted counts where available;
- show DDL progress as `completed / total`, percentage, rate, and ETA;
- show the currently completed or active object using owner, object type, and name;
- show metadata families by name rather than emitting duplicate or noisy updates;
- show terminal-safe failure messages while preserving detailed errors in the file log;
- avoid printing tracing records to the terminal, including startup and repository `info!` records;
- degrade safely when console output is disabled or not interactive.

Representative output:

```text
oradoc  v0.1.0
─────────────────────────────────────────────
✓ Configuration loaded
✓ Oracle session pool ready             5 sessions
✓ Discovered objects                    9,686
✓ Metadata collected                    7 families
⠋ Extracting DDL                        3,906 / 9,686
  current: HR.TABLE EMPLOYEES
  rate: 20.6 objects/s · ETA 4m 40s
```

Exact colors and glyphs may follow the terminal capabilities and existing indicatif conventions, but the semantic fields above are required.

## Logging behavior

The tracing subscriber will retain the configured `EnvFilter`, redacting field formatter, rolling policy, and non-blocking file writer. The console formatting layer will be removed. `tracing::info!`, `debug!`, `warn!`, and `error!` remain the mechanism for diagnostic records and must not be replaced wholesale with terminal messages.

Fatal and recoverable errors will be reported to the terminal through the progress presentation API and logged with tracing. Direct `println!`, `eprintln!`, and ad-hoc progress-bar construction in the orchestrator will be removed from the normal pipeline path.

## Progress API boundaries

The progress module will provide focused operations for:

- creating and finishing named pipeline stages;
- recording stage success, warning, and failure states;
- creating the DDL progress bar;
- updating DDL progress with object identity and outcome;
- formatting object labels and human-readable counts/rates/ETAs.

The module will not access Oracle, mutate the schema model, write files, or emit tracing records. It will be straightforward to unit-test using formatting helpers and an isolated `MultiProgress`.

## Error handling

Progress rendering must never change the pipeline's error semantics. If terminal presentation cannot be initialized, extraction continues with a no-op or minimal progress presenter while tracing continues to the file. A failed object produces one terminal failure indication and one detailed tracing error; successful objects advance the aggregate bar without creating an unbounded permanent line per object.

## Testing and verification

Tests will prove:

1. object labels include owner, object type, and name;
2. count, rate, and ETA formatting is stable for representative values;
3. telemetry configuration creates file logging without a console tracing layer;
4. sensitive values remain redacted;
5. the existing full test suite continues to pass.

Verification will include `cargo fmt --check`, `cargo test`, and `cargo clippy --all-targets --all-features -- -D warnings` when supported by the current dependency/toolchain setup.

## Compatibility and constraints

- Keep the current Rust edition and dependency versions unless implementation requires a justified change.
- Preserve non-blocking file logging and the existing rolling policies.
- Preserve sensitive-data redaction for file records.
- Preserve pipeline stages, extraction concurrency, summary accounting, exit codes, and generated artifacts.
- Do not add a second logging framework or make repository layers depend on indicatif.
