## Why

The box should keep only what will still be worth carrying in decades: sandboxed JS, JSON in/out,
SSRF-guarded `http`, and the value utils. Three remaining features fail that test. They bind the
box to short-lived protocols or duplicate the gateway's job:

- `s3` pins one vendor's signing scheme (SigV4) into the engine. It also makes the box hold a
  backend credential (`access_key`/`secret_key`), which contradicts the "holds no backend
  credentials" stance.
- OTLP trace push pulls a second protocol stack (`tonic`/`prost`/`h2` + the OpenTelemetry SDK) into
  the binary to export one span per request, and that span duplicates the gateway's own.
- `POST /batch` is a fan-out that the gateway in front of the box already owns. It is the only
  reason the box has a second execution endpoint.

Several specs and docs also still describe features that earlier changes removed (db resilience
tiers, `db`/`mail` product ideas, pgbouncer pooling). This change prunes them too.

Backward compatibility is explicitly **not** required: there are no shims, no deprecation window
and no removed-config guards.

## What Changes

- **BREAKING**: remove the in-engine `s3` capability: `$std.s3`, the `config.s3` block, the `s3`
  cargo feature, the `_throws` feature and `capability_fault_json`, the `S3_*` error codes,
  `meta.io.s3`, and the `s3` Prometheus series. Object storage is reached via a presign/storage
  service behind `$std.http`, or via an embedder's own `CapabilityDef`.
- **BREAKING**: remove OTLP trace export: the `telemetry` config block (`otlp_endpoint`,
  `sample_ratio`, `service_name`) and the `opentelemetry*`/`tracing-opentelemetry` dependencies.
  Trace correlation stays: a valid incoming W3C `traceparent` supplies `meta.trace_id`, which is
  stamped on the structured JSON stdout log line.
- **BREAKING**: remove `POST /batch` and everything that serves it: the `batch` config block, the
  `BATCH_RESPONSE_TRUNCATED` code, the phased batch lifecycle, and the batch body limit.
  `POST /execute` becomes the only execution endpoint.
- Remove stale spec requirements for removed db features (resilience Tiers 0/2/3: statement-timeout
  clamp, query deadline, per-target circuit breaker).
- Prune stale docs: `06-s3.md`, `design/batch-lifecycle.md`, `design/pooled-capabilities.md`,
  `design/product-ideas.md`, and the s3/batch/OTLP passages in the README, guides, deployment,
  security-hardening, error catalogue and CLAUDE.md.

## Capabilities

### New Capabilities

_None._

### Modified Capabilities

- `s3`: every requirement removed. The capability no longer exists.
- `batch-execution`: every requirement removed. The endpoint no longer exists.
- `observability`: distributed tracing (OTLP push) is replaced by trace-context propagation into
  logs. Structured logging and the correlation id no longer reference a collector or exported span.
- `execution`: `/execute` is the single execution endpoint, and the taxonomy drops `S3_FORBIDDEN`.
- `capability-registry`: the built-in set, the mux-bypass surface and the minimal core build shrink
  to `http` alone.
- `std-namespace`: `s3` is no longer a `$std` member or a removed-global name.
- `resilience`: remove the stale db-only Tiers 0, 2 and 3.

## Impact

- **Code**:
  - `runlet-core`: `s3.rs` and the `js/s3.{js,d.ts}` files are deleted. `engine/{inject,mod,types}`,
    `errors.rs`, `metrics.rs`, `std.js`, `std_freeze.js`, `base.d.ts`, `Cargo.toml` and
    `container/types.d.ts` are updated.
  - `runlet`: `handler/batch*.rs` is deleted. `telemetry.rs`, `handler/telemetry.rs`,
    `handler/{mod,lifecycle,response,types}`, `config/`, `main.rs` and `status.rs` are updated.
- **API**: `/batch` returns 404. `$std.s3` is `undefined`. `meta.io.s3` disappears. `meta.trace_id`
  is a generated id unless a valid `traceparent` arrives.
- **Config**: the `s3`, `batch` and `telemetry` blocks are dropped with no load-time guard.
- **Dependencies**: `opentelemetry`, `opentelemetry_sdk`, `opentelemetry-otlp`,
  `tracing-opentelemetry` and their transitive dependencies (`tonic`, `prost`, `h2`, …) leave the
  tree. `reqwest` stays for `http`. Re-run `cargo vet` / `cargo deny` afterwards.
- **Tests**: Rust `batch_tests.rs` and the s3/telemetry unit tests are removed. In
  `tests/test_simple.py`, `test_batch`, `test_telemetry_tracing` and the s3 sections are removed.
