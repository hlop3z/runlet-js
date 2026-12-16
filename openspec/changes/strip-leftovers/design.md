## Context

Three lean-down changes removed the broker, the edge-trust layer, `s3`, OTLP export and `/batch`.
A survey afterwards found a few leftovers (see proposal). Most are file deletions with no design
content. One is not: replacing the OpenTelemetry propagator, which `slim-surface` deliberately
kept as "the adopted, not hand-rolled, `traceparent` parser". That reverses an earlier
build-vs-adopt call, so it gets a decision record here.

Today `crates/runlet/src/handler/telemetry.rs` uses `opentelemetry` +
`opentelemetry_sdk::propagation::TraceContextPropagator` only to read `traceparent` and pull out
the trace id. Nothing is exported, no global provider is installed, and `tracestate` is unused.

## Goals / Non-Goals

**Goals:**
- Remove dead files, a stale comment and the bench crate, with no runtime behavior change.
- Drop both OpenTelemetry crates. Correlation-id behavior stays the same as today for every
  well-formed header, and the validity rules now written in the observability delta spec are met.

**Non-Goals:**
- Touching `metrics::Capability` (kept as the in-engine-capability extension point).
- Any change to the module registry, `examples/kv-capability`, or the `tauri-embed` example's code.
- Reworking `docs/design/allocator-scaling.md`. It stays as the historical record of the
  allocator decision, with a note that the `sweep` bin it cites has been removed.

## Decisions

### D1 — Build a local `traceparent` parser (build-vs-adopt: **Build**)

| Option | Verdict |
|---|---|
| Rent | No service applies. This is parsing one header in-process. |
| Adopt (keep `opentelemetry` + `_sdk` 0.28) | Correct, but brings two crates and their transitive graph (plus cargo-vet audit and bump churn) to read 55 bytes. The SDK's tracer machinery is compiled in only to be unused. |
| Adopt (smaller crate, e.g. a standalone `traceparent` / `w3c-trace-context` parser) | No candidate is mature or widely depended on. It would trade a well-audited dep for an obscure one, which is worse on the maturity rubric. |
| Extend / Fork | Nothing to extend. Forking the propagator to keep one function is silly. |
| **Build** | ✅ The format is a fixed-width, fully specified W3C grammar with no crypto, no state and no I/O. A wrong result can only cost correlation (fallback to a fresh UUID), never safety: the id is a log field and response metadata, never an auth or routing input, and the parser accepts only `[0-9a-f]` before echoing. |

**Why Build passes the "adopt before you build" bar:** the rule targets correctness-, security-
and reliability-critical code. This parser is none of those. Its failure mode is a fresh UUID,
the grammar is about 20 lines of `str` splitting, and the delta spec turns every validity rule
into a test scenario. A crate kept only for this one function is the over-adoption the hierarchy
is also meant to prevent.

**Shape:** a private `fn parse_traceparent(&str) -> Option<&str>` returning the trace-id slice,
used by `resolve_trace_id`. No `unwrap`, no indexing panics (use `split('-')` +
`str::len` + `bytes().all(...)`), and no arithmetic, to fit the lint gauntlet. The
`HeaderExtractor` adapter and `PROPAGATOR` static are deleted.

**Deliberate parity deviation:** the OTel 0.28 propagator also rejects version-`00` headers whose
flags byte is greater than `02`. W3C says receivers must not reject unknown flags, so the local
parser follows W3C and accepts any 2-hex flags. The only effect is that a header OTel would have
ignored now gets correlated.

### D2 — Remove `runlet-bench` outright rather than excluding it from the workspace

Keeping it as a non-member would leave code that nothing builds and that rots, which is what
`sweep.sh` turned into. Its findings already live in `docs/design/allocator-scaling.md` and the
memory record. If benchmarking is needed again, git history has the crate.

### D3 — Hasura: delete rather than relocate

A recipes repo does not exist, and creating one is out of scope. The module stays recoverable from
git history. `docs/README.md` renumbers its list, and the `10-datetime` "Next" link points to
`12-text.md`. File numbers are not renamed, since gaps already exist (`04`, `06`–`08`).

## Risks / Trade-offs

- [Local parser drifts from W3C] → Spec scenarios cover each rule. Unit tests include the four
  existing cases plus uppercase, zero parent id, `ff` version, wrong lengths, extra fields on `00`,
  and an accepted future version.
- [Dropping the bench loses regression signal on throughput] → It was never in CI, so no signal was
  being collected. RPS work is closed by decision.
- [`cargo vet` fails after removing deps] → Run `cargo vet prune` and commit the `supply-chain/`
  diff in the same change.
- [Someone relied on `docs/11-hasura.md` links] → It's an internal guide page. Git history keeps it.

## Migration Plan

Single commit series on a branch; no config or API changes, so no deploy coordination. Rollback =
revert.
