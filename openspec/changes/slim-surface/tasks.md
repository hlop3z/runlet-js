## 0. Gate

- [x] 0.1 Run `/opsx:decide` for D5 (traceparent parsing: adopt the OTel `TraceContextPropagator` vs hand-roll) and record it in design.md. Confirm the minimal `opentelemetry_sdk` feature set that exposes the propagator without pulling in `tonic`.
- [x] 0.2 Branch off `main` (`refactor/slim-surface`)

## 1. Remove the `s3` capability (runlet-core)

- [x] 1.1 Delete `crates/runlet-core/src/s3.rs`, `src/js/s3.js` and `src/js/s3.d.ts`. Remove the `mod s3` / re-exports from `lib.rs`.
- [x] 1.2 Remove the s3 injection, collector and `ExecMetrics.s3` plumbing from `engine/{inject,mod,types}.rs` and `host.rs`
- [x] 1.3 Remove `capability_fault_json` and the `_throws` cfg blocks from `errors.rs`, and remove `ErrorSource::S3` plus its parse arm. Keep the `__runlet` tag and `api_inband_error_json`.
- [x] 1.4 Remove `Capability::S3` and its histogram from `metrics.rs`
- [x] 1.5 Remove `s3` from `js/std.js`, `js/std_freeze.js` and `js/base.d.ts`, and fix the stale `db.js, redis.js` wording in `js/io.js`
- [x] 1.6 In `runlet-core/Cargo.toml`, drop the `s3` and `_throws` features, collapse `_io` into `http` (`full = ["http"]`), and rewrite `cfg(feature = "_io"|"s3")` → `cfg(feature = "http")` / delete it
- [x] 1.7 Remove s3 assertions from core unit tests (`std_namespace_tests`, `ssrf.rs`, `capability.rs`, `bytesize.rs` and the others the grep shows). Regenerate `container/types.d.ts` and keep `types_dts_is_up_to_date` green.
- [x] 1.8 In `runlet`, remove the `config.s3` wiring (`config/mod.rs`, `main.rs`), `meta.io.s3` (`handler/response.rs`, `types.rs`), the s3 status mapping (`status.rs`) and the `S3_*` codes
- [x] 1.9 Verify: `grep -rni "s3" crates` shows only incidental hits, and `cargo build -p runlet-core --no-default-features` plus `--features http` both succeed

## 2. Replace OTLP export with traceparent propagation (runlet)

- [x] 2.1 Rewrite `runlet/src/telemetry.rs` init to set up only the JSON stdout `tracing-subscriber` layer. Delete the tracer provider, sampler, exporter and shutdown guard (`main.rs:57-60, 208`).
- [x] 2.2 Rewrite `handler/telemetry.rs`: extract with `TraceContextPropagator` over `HeaderExtractor`. If the `SpanContext` is valid, use its trace id. Otherwise generate a UUID. Record `trace_id` on the `execute` span and drop `otel.kind` and `set_parent`.
- [x] 2.3 Delete `TelemetryConfig` and the `telemetry` field from `config/mod.rs` and its tests
- [x] 2.4 Drop `opentelemetry-otlp` and `tracing-opentelemetry` from the workspace and `runlet` Cargo.toml, and narrow `opentelemetry_sdk` features per 0.1
- [x] 2.5 Add unit tests for a valid traceparent (adopted), a malformed or all-zero one (fallback id, no error) and an absent one (fallback), plus a log-line `trace_id` == `meta.trace_id` check
- [x] 2.6 Verify that `cargo tree -i tonic`, `cargo tree -i prost` and `cargo tree -i ring` are all empty

## 3. Remove `POST /batch` (runlet)

- [x] 3.1 Delete `handler/batch.rs`, `handler/batch_items.rs` and `handler/batch_tests.rs`, and remove their `mod` lines
- [x] 3.2 Remove the `/batch` route and its body limit from `main.rs`, and `BatchConfig` and the `batch` field from `config/` (plus tests)
- [x] 3.3 Trim `handler/lifecycle.rs` and `handler/types.rs` to what `/execute` uses, removing batch-only fair-share queueing and the `BATCH_RESPONSE_TRUNCATED` code
- [x] 3.4 Remove the batch cases from `execute_status_tests.rs` and the batch mentions in `base.d.ts`
- [x] 3.5 Add or confirm a test that `POST /batch` → 404

## 4. Integration suite

- [x] 4.1 In `tests/test_simple.py`, remove `test_batch`, `test_telemetry_tracing` and the s3 config/sections, and update the `main()` call list
- [x] 4.2 Add a traceparent case to `test_meta`: a valid header makes `meta.trace_id` equal the propagated id

## 5. Stale specs and docs

- [x] 5.1 Delete `docs/06-s3.md`, `docs/design/batch-lifecycle.md`, `docs/design/pooled-capabilities.md` and `docs/design/product-ideas.md`
- [x] 5.2 Edit the s3, `/batch`, OTLP and db/mail passages out of `README.md`, `docs/README.md`, `03-capabilities.md`, `99-errors.md`, `deployment.md`, `security-hardening.md`, `modules.md`, `design/{composable-core,resilience,diagnostic-logging,effects-channel}.md`, and fix the links to deleted pages
- [x] 5.3 Update CLAUDE.md: one built-in (`http`), observability as metrics pull + JSON logs with propagated `trace_id`, no `/batch` section, and no credential-holding capability
- [x] 5.4 `grep -rniE "s3|/batch|otlp|opentelemetry|pgbouncer|\bmail\b" docs README.md CLAUDE.md` should return only intentional hits

## 6. Verify and close

- [x] 6.1 Run the full gate in the Docker build env: `cargo clippy` (re-run until clean), `cargo test`, then `cargo fmt --all --check`
- [x] 6.2 Supply chain: `cargo vet prune`, `cargo deny check`, `cargo audit`
- [x] 6.3 Integration: `task test-backends-up` + `python tests/test_simple.py` all green
- [ ] 6.4 `openspec validate slim-surface --strict`, then `/opsx:sync` and `/opsx:archive`
