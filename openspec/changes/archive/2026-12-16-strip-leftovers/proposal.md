## Why

The lean-down changes (`drop-egress-broker`, `drop-edge-trust`, `slim-surface`) took out the
large surfaces but left smaller leftovers behind: scripts nothing runs (one of them still loops
over the removed `s3` feature), a bench crate for RPS work that is now closed, a module for one
vendor in a repo whose rule is "no vendor driver", a pitch essay inside a code example, and two
OpenTelemetry crates kept only to parse one header. Each one is weight that misleads readers or
costs build time without doing anything for the box.

## What Changes

- Delete `scripts/sweep.sh`. It still loops over the removed `s3` feature and nothing calls it.
- Delete the dev scripts nothing calls: `scripts/loc_count.sh`, `scripts/format_markdown.sh`, `scripts/mcp_init.py`.
- Fix the `runlet-core/Cargo.toml` comment that calls `tokio` vestigial. `partition.rs` (semaphores) and `ssrf.rs` (`spawn_blocking` DNS) both use it.
- Remove the vendor-specific `modules/hasura/client.mjs` and `docs/11-hasura.md`, and repoint the "Next" link in `docs/10-datetime.md`. The generic module registry stays.
- Remove the `runlet-bench` crate from the workspace (criterion benches plus the `sweep` bin). The RPS work is closed and CI does not run it.
- Remove `examples/tauri-embed/IDEAS.md`, a positioning essay. The example code stays.
- Replace `opentelemetry` + `opentelemetry_sdk` with a small local W3C `traceparent` parser in `crates/runlet/src/handler/telemetry.rs`. Externally visible behavior does not change. The spec now spells out the validity rules so the parser has an exact contract to meet.
- Out of scope: the single-variant `metrics::Capability` enum stays as the extension point for future in-engine capabilities.

None of these are **BREAKING** for `/execute` clients. Embedders lose only the unpublished bench crate and an example doc.

## Capabilities

### New Capabilities

_None._

### Modified Capabilities

- `observability`: the "Trace-context propagation into logs" requirement now states exactly when a `traceparent` counts as valid (lowercase hex, non-zero trace and span ids, version not `ff`). This is the parity contract for the local parser that replaces the OpenTelemetry propagator.

## Impact

- **Dependencies:** `opentelemetry`, `opentelemetry_sdk`, `criterion` and the bench-only `mimalloc` edge leave the workspace graph. `Cargo.lock` shrinks. `supply-chain/` needs `cargo vet prune`.
- **Code:** `crates/runlet/src/handler/telemetry.rs` (parser plus tests), `crates/runlet/Cargo.toml`, the root `Cargo.toml` (workspace members and deps), `crates/runlet-core/Cargo.toml` (comment).
- **Files removed:** `crates/runlet-bench/`, `scripts/{sweep.sh,loc_count.sh,format_markdown.sh,mcp_init.py}`, `modules/hasura/`, `docs/11-hasura.md`, `examples/tauri-embed/IDEAS.md`.
- **Docs:** `CLAUDE.md` (bench-crate mention, OTel wording), `docs/10-datetime.md` link, plus any README or docs index entry for Hasura or the bench.
