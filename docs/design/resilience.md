# Resilience: deadlines, bulkheads, and fairness

> **Behavioral contract → [`openspec/specs/resilience`](../../openspec/specs/resilience/spec.md).**
> The testable requirements for each tier (clamp, bulkhead, deadline, partition fairness)
> live there. This note is the **rationale**: why each layer exists, the async-Rust pitfalls
> it navigates, and the measured A/B results — the "why" a spec doesn't carry.

## Scope

The box links **no database driver and ships one in-engine capability** (`http`, SSRF-guarded);
anything else is a service the operator runs next to the box and reaches over `http`, or a
`CapabilityDef` an embedder compiles into their own binary. The **box-side** resilience tiers
are therefore:

| Tier | Layer                              | What it guarantees                                                                 |
| ---- | ---------------------------------- | ---------------------------------------------------------------------------------- |
| 1    | **Bulkhead (bounded concurrency)** | A slow downstream can't consume all threads; excess load fast-fails 503            |
| 2    | **Wall-clock deadline**            | An execution — and every outbound call inside it — is bounded                      |
| 5    | **Per-partition fairness**         | One key can't monopolize a pod (per-pod cap; global fairness is the gateway's job) |

Deeper connection-side tiers (server-side statement timeouts, connect breakers, pooler
timeouts) are **not box concerns** — they belong to the database or service behind `http`,
which owns its own driver, connections and credentials. The historical measurements that
motivated them (and a `pooled-capabilities.md` design note) lived in the pre-broker era and
were retired with it; the patterns still apply to whoever runs that service.

## The principle

Enterprise-grade resilience for a timeout is never a single mechanism — it is **defense in
depth with a server-enforced ceiling the client cannot raise**. Any single timeout can be
lost or bypassed: a wall-clock interrupt cannot cancel a blocking syscall, and a client-side
cap can always be configured away. So each layer catches what the one below it missed, and
when a timeout _does_ fire the failure stays contained instead of cascading into an SLO
breach.

## The failure this defends against

QuickJS is synchronous and single-threaded, so execution runs on
`tokio::task::spawn_blocking` — and the `QuickJS` wall-clock interrupt **cannot cancel a
blocking syscall** inside a script (a hung `$std.http` connect, or a blocking call in an
embedder's composed capability backend). Under load against a degraded downstream,
**unbounded** execution concurrency would mean hundreds of executions each pinning a thread
plus a connection: the service collapses before any per-call timeout matters. That is the
SLO killer, and it is independent of the timeout question — hence Tier 1.

### Tier 1 — bulkhead

`engine.max_concurrent_executions` bounds in-flight executions via a `tokio::sync::Semaphore`
held across the `spawn_blocking` span (`0` = auto = `pool_size × 16`, auto-enabled because
unbounded concurrency is a latent bug with no upside). Acquisition is **fast-fail**: when
saturated, `/execute` returns `503 OVERLOADED` (runtime, retryable, owner operator)
immediately rather than queueing — moving the latency problem into a queue only defers the
SLO breach. Fast-fail plus client backoff beats unbounded buffering. Cheap validation errors
(malformed body, oversize, unknown key) return _before_ taking a permit, so a flood of bad
requests cannot exhaust the bulkhead. The bound is tuned to the downstream connection budget
of whatever the box talks to; a per-capability tighter bound is a later refinement.

### Tier 2 — wall-clock deadline

Every execution carries a wall-clock budget (`timeout_ms`), enforced by the engine's
interrupt handler; it bounds the whole handler **including every outbound `http` call**, so
a slow downstream can never hold a runtime slot longer than the deadline. Cancellation is
honored **by teardown, not an explicit cancel token**, and this is correct _because of
runlet's model_: each request gets a fresh `Context` and a fresh pooled runtime, and outbound
connections are per-call — dropping the timed-out execution frees the slot and the socket
closes, which aborts the in-flight call. (An explicit cancel token is a possible refinement
for embedders whose composed backends keep pooled connections.)

Implementation respects the async-Rust principles below: the blocking JS work stays on
`spawn_blocking` (never a runtime worker); the multi-thread runtime drives any async I/O on
a worker while the blocking thread runs QuickJS; and the JS context never crosses an
`.await`.

### Tier 5 — per-partition fairness

The global bulkhead (Tier 1) protects a pod but sheds load _indiscriminately_: a historical
A/B harness measured a good tenant being rejected alongside a noisy one (the victim partition
succeeded on zero requests). Tier 5 adds a per-key concurrency cap underneath the global one.
A request carries a **partition key** (`X-Partition-Key` header, or a `partition` body field
— header wins; both caller-set, never script-set), and a key over its share fast-fails
`503 PARTITION_OVERLOADED` _even when global capacity remains_. The key is whatever the
operator/gateway chooses to isolate on — a tenant, an API key, a route. Keys hash into a
fixed array of semaphores (`PartitionLimiter`), so memory is constant and there is no per-key
lifecycle; a single pod never holds more than the bulkhead's worth of _concurrent_ keys, so
collisions stay rare no matter how many keys exist overall. Opt-in via
`max_concurrent_per_partition` (0 = off).

This is a _per-pod_ control, not a global guarantee. Under k8s with N replicas behind a load
balancer, the effective ceiling is per-pod × N, and it drifts as the HPA scales. **Global
per-partition fairness belongs at the gateway** — the one component with the fleet-wide view
of a key, and the place built for millions of tenants (rate limiting, often Redis-backed).
runlet's role is local self-protection: the global bulkhead stops the pod falling over; the
per-partition cap stops one key monopolizing a _single_ pod under sticky routing, hot-key
skew, or a gateway gap. The reference deployment is therefore: **gateway = global per-key
policy (rejects over-quota before fan-out); runlet = per-pod bulkhead + per-pod partition
backstop.** A true global limit enforced _in_ runlet would require a shared store (Redis) on
the hot path — feasible but adds a dependency, latency, and crash-leak handling; it is an
opt-in path, not the default.

## Observability — `GET /metrics`

The resilience tiers are only operable if they can be _seen_ firing. runlet exposes a
dependency-free Prometheus text endpoint (`src/metrics.rs`, no client library) with
process-wide atomic counters incremented on each request's terminal outcome, plus live gauges
read at scrape time: `runlet_executions_total{outcome}` (success / script_error /
capability_error / timeout / memory_limit / malformed_response / internal_error),
`runlet_rejections_total`, `runlet_overload_total{scope}` (global bulkhead vs partition cap),
and `runlet_bulkhead_permits_available` / `_total`. Shed load (Tier 1/5) and bulkhead
headroom are alertable without log parsing. Execution wall-clock latency is exposed as a
Prometheus histogram (`runlet_execution_duration_seconds`, fixed buckets from 1 ms to 10 s)
covering every execution that ran, so SLO latency objectives (p50/p95/p99 via
`histogram_quantile`) are computed at the dashboard, not pre-baked. The buckets are integer-
microsecond comparisons on the hot path (no float), and the implicit `+Inf` bucket plus
`_sum`/`_count` follow the standard exposition. Per-capability op latency is exposed the same
way as a single labeled family `runlet_capability_op_duration_seconds{capability="http"}`
(fed from the per-op `duration_us` already drained into `meta`), so a slow _downstream_ is
attributable — not just a slow total execution.

## Async-in-Rust principles

The rules the execution model follows:

1. **Timeout ≠ cancellation.** A wall-clock interrupt stops _at the next interrupt check_; a
   blocking call mid-handler is never preempted. Code that believes an interrupt cancels a
   blocking syscall does not; it is the single most common mistake here.
2. **Cancellation is cooperative, not preemptive.** The deadline's job is to stop _scheduling_
   more work and free the slot when the current step ends; genuine async I/O inside a handler
   gets the same bounded treatment via its own timeouts.
3. **A cancelled connection is dirty.** Dropping an in-flight call can leave its connection in
   an unknown state. It must be discarded, never returned to a pool for reuse — silent reuse
   corrupts the next call. (The box's per-call connections make this automatic.)
4. **Never block the async runtime.** CPU-bound `QuickJS` execution stays on `spawn_blocking`
   even when outbound I/O is async. Calling blocking work on async runtime threads starves
   the executor; this is the canonical "the service froze under load" async-Rust bug.
5. **Bound everything; backpressure is not optional.** Async makes it trivial to accept
   unbounded work (spawn-per-request, unbounded channels) and OOM under load. Every queue is
   bounded, every fan-out has a ceiling (Tier 1 is the first instance).
6. **`Send`/`!Send` across `.await`.** rquickjs `Context` is `!Send`, part of why execution is
   isolated to a blocking task — any async refactor must respect this and keep the JS context
   off the async boundary.

## Validation: A/B stress testing (historical)

The model is measured, not trusted on reasoning alone. A since-retired stress harness managed
the server lifecycle itself (one variant at a time, so config is the only variable), flooded
`/execute` with concurrent slow requests, and interleaved a "victim" — a well-behaved
partition's normal fast requests — to measure noisy-neighbor impact. Under overload the
bulkhead build shed the excess as instant rejections (429 at the time; now 503) and held p99 ~40 ms while the baseline queued
into saturation and climbed to multi-second tails; and the same harness exposed that a
_global_-only bulkhead rejects the good partition alongside the flood (0 succeeded, 28 shed) —
bounding the victim's latency but not letting it through. That gap is the concrete motivation
for Tier 5: with `max_concurrent_per_partition` set, the noisy partition sheds on its _own_
cap (`PARTITION_OVERLOADED`) while the good one keeps its share (18 of 18 through at p99
0.09 s). The integration suite asserts the same mechanism (a noisy partition sheds
`PARTITION_OVERLOADED` while a good one gets through).

**No silent caps in the harness.** A backend expected to be up that is unreachable must fail
the run loudly, not skip — a regression that hides as a skip is how a pooler-connectivity
break nearly slipped through in the pre-broker era.
