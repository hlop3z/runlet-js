## Context

This is part 3 of the lean-down, after `drop-egress-broker` and `drop-edge-trust`. The gateway in
front of the box owns identity, authz, quota and log routing. Three features are left that tie the
box to short-lived protocols or duplicate the gateway (see `proposal.md`):

- **`s3`** (`runlet-core/src/s3.rs`, 1,069 lines, plus `js/s3.{js,d.ts}`): SigV4 presign/POST-form
  signing, `usage`, and `delete`. `S3Config` holds `access_key`/`secret_key`. It is the only
  *throwing* in-engine capability, so it alone motivates the `_throws` feature and
  `errors::capability_fault_json`.
- **OTLP export** (`runlet/src/telemetry.rs`, `runlet/src/handler/telemetry.rs`, the `telemetry`
  config block): it pulls in the `opentelemetry`, `opentelemetry_sdk`, `opentelemetry-otlp`
  (→ `tonic`/`prost`/`h2`) and `tracing-opentelemetry` crates. Today a propagated `traceparent` only
  reaches `meta.trace_id` when OTLP is configured. With tracing off, the box always mints a UUID.
- **`/batch`** (`handler/batch.rs`, `batch_items.rs`, `batch_tests.rs`, the `batch` config block, the
  route and body limit in `main.rs`): an HTTP-layer fan-out over the shared per-request path.
  `runlet-core` does not know about it.

Stale artifacts from earlier removals: resilience spec Tiers 0/2/3 (the db statement-timeout,
query deadline and breaker, none of which are implemented any more), plus
`docs/design/{pooled-capabilities,product-ideas}.md` and scattered `db`/`mail` prose.

Backward compatibility is **not** required (user decision).

## Goals / Non-Goals

**Goals:**
- Remove `s3`, OTLP export and `/batch` completely: code, config, features, deps, tests, specs, docs.
- Keep W3C trace correlation (`traceparent` → `meta.trace_id` → stdout log line) and make it
  unconditional, so it no longer depends on OTLP being configured.
- After the change the box holds no backend credential and has one execution endpoint.
- Leave the specs and docs describing only what exists.

**Non-Goals:**
- No replacement s3 module or presign service shipped in this repo. Docs point at the two
  supported extension paths.
- No change to `http`/SSRF, the value utils, the `__runlet` error-tag contract, the `$std.io` mux,
  partition fairness, the bytecode cache or Prometheus `/metrics`.
- No load-time guard for the removed config blocks, and no deprecation period.
- No edits to `openspec/guidelines.md`. The OTel guidance still holds (see D5).

## Decisions

**D1: one change, four independent task groups.** The groups are s3, OTLP, `/batch`, and stale
specs/docs. They share no code, so each lands as its own commit and can be reviewed or reverted
alone. *Alternative*: three separate changes. Rejected because the specs/docs pruning touches the
same files (README, CLAUDE.md, deployment) for all three, and it is cheaper to do in one pass.

**D2: drop removed config blocks silently, with no guard.** `Config` does not set
`deny_unknown_fields`, so a leftover `s3`, `batch` or `telemetry` block is ignored. *Alternative*:
extend `config/guards.rs::REMOVED_SECTIONS` to refuse such configs at startup (the drop-edge-trust
precedent). Rejected per the no-backcompat decision. Each removal still fails visibly at the point
of use: `$std.s3` is `undefined` (TypeError → script error), `/batch` returns 404, and traces stop
appearing in the collector. The existing `trusted`/`events` guards stay untouched.

**D3: nothing replaces `s3` in the box. Docs point at two existing paths.**
(a) A presign/storage service run next to the box, reached with `$std.http` via an allowlisted
`host:port`. It holds the credentials.
(b) An embedder's own `CapabilityDef` (see `examples/kv-capability`).
*Alternative*: a pure-JS SigV4 module over `$std.crypto.hmac`. Rejected: `hmac_op` takes UTF-8
string keys and returns encoded output, so it cannot chain the binary signing keys
(`kDate→kRegion→kService→kSigning`). Fixing that means adding surface, and the secret would still
live in the box.

**D4: delete only the s3-specific error machinery.** Remove `capability_fault_json`, the `_throws`
feature and `ErrorSource::S3`. Keep the `__runlet` tag, `js/ffi.js` unwrap and `classify.rs`, which
the `$std.io` mux / `EgressError` path still uses. Collapse the `_io` marker into `http` because
`http` becomes its only enabler: `full = ["http"]`, and `cfg(feature = "_io")` becomes
`cfg(feature = "http")`. *Alternative*: keep `_io` for the smaller diff. Rejected because a marker
with a single member is indirection with no purpose.

**D5: parse `traceparent` with OpenTelemetry's propagator and drop only the export path.**
`openspec/guidelines.md` lists observability and standard-format parsing as *never hand-roll*. So:
- Keep `opentelemetry` + `opentelemetry_sdk` (`default-features = false`, propagator/trace types
  only). `TraceContextPropagator::extract` over the existing `HeaderExtractor` gives a
  `SpanContext`. If it is valid, its `trace_id` becomes the correlation id. Otherwise fall back to
  the existing UUID.
- Drop `opentelemetry-otlp` (the whole gRPC stack), `tracing-opentelemetry`, the tracer provider,
  sampling, the shutdown guard and `config.telemetry`.
- Record `trace_id` as a field on the `execute` tracing span. The JSON layer already uses
  `with_current_span(true)`, so every request log line carries it.

*Alternative*: hand-parse the 55-character header. Rejected because it conflicts with the
never-hand-roll rule, even though the parse is tiny. `/opsx:decide` confirms this choice and
records it. The OTel guidance is unaffected: the box *propagates* context through the OTel API, and
the gateway owns export.

> **Decision (`/opsx:decide`): Adopt.** Use `opentelemetry_sdk::propagation::TraceContextPropagator`
> (`opentelemetry` + `opentelemetry_sdk` 0.28, `default-features = false, features = ["trace"]`),
> called directly with no global propagator or tracer provider. This is mandatory-adopt under the
> never-hand-roll rule (standard-format parsing, observability). Maturity: the CNCF OpenTelemetry
> Rust SDK is already vetted in this tree. Verified: `cargo tree -p runlet` contains no `tonic`,
> `prost` or `ring`.

**D6: `/batch` removal leaves the shared per-request path as `/execute` uses it.** Delete the route,
its body limit, `BatchConfig`, `handler/batch*.rs` and the `BATCH_RESPONSE_TRUNCATED` code. Shrink
`lifecycle.rs` to whatever `/execute` still calls. Delete batch-only queueing (fair-share
admission). Keep per-partition fast-fail fairness (resilience Tier 5).

**D7: metrics shrink with the capability set.** `metrics::Capability::S3` and its histogram go, so
`runlet_capability_op_duration_seconds{capability="s3"}` disappears, as does `meta.io.s3`. The
dynamic `meta.io` map needs no shape change.

**D8: docs are pruned, not rewritten.** Delete `docs/06-s3.md`,
`docs/design/batch-lifecycle.md`, `docs/design/pooled-capabilities.md` and
`docs/design/product-ideas.md` (stale wholesale). Edit the s3/batch/OTLP/db passages out of the
README, `docs/README.md`, `03-capabilities.md`, `99-errors.md`, `deployment.md`,
`security-hardening.md`, `composable-core.md`, `resilience.md`, `diagnostic-logging.md`,
`effects-channel.md`, `modules.md`, `js/io.js` comments and CLAUDE.md. Keep the numbering gaps in
`docs/` rather than renumbering, since external links may point at them. Regenerate
`container/types.d.ts` (the D11 golden test).

## Risks / Trade-offs

- [An operator keeps `config.s3` and expects presigning to work] → `$std.s3` is undefined, so the
  first call fails loudly as a script error. This is accepted under D2.
- [Traces silently stop reaching the collector] → the gateway's spans still carry the trace, and
  the box's `trace_id` in logs and `meta` still joins them. Accepted.
- [Clients that batched now pay N round trips] → the gateway fans out over localhost/HTTP/2.
  Throughput is bounded by the same bulkhead either way.
- [`opentelemetry_sdk` with `default-features = false` may not expose the propagator] → verify the
  feature set at `/opsx:decide`. If it needs `trace`, enable just that. It must not pull `tonic`.
  Check with `cargo tree -i tonic` (expect empty).
- [The supply-chain gate trips on lockfile churn] → run `cargo vet prune` and `cargo deny check`
  after the dependency removal. Dependencies only shrink, so no new exemptions are expected.
- [The D11 golden test or clippy surfaces dead code once features collapse] → run `cargo clippy`
  until clean (per CLAUDE.md, `cargo build` is not enough), then `cargo fmt --all --check`.

## Migration Plan

There is no runtime migration (no backward compatibility). Deploy is an ordinary release. Rollback
means reverting the merge commit or a single task-group commit.

## Open Questions

- Does any downstream dashboard read `meta.io.s3` or `capability="s3"`? Assumed no (pre-publish).
- Delete the `trusted`/`events` `REMOVED_SECTIONS` guards too, for consistency with D2? Kept for
  now as out of scope.
