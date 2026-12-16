# tenant-metering Specification

## Purpose

Per-request, per-tenant usage events — the billing / quota-tuning record. For every executed
request the box emits one `usage` event attributed to the trusted tenant and plan, carrying the
usage dimensions already computed in the response `meta` (execution time, per-capability operation
counts, input sizes, outcome). Events share a versioned envelope
with a per-event `event_id` dedup key and are emitted non-blocking + fail-open, so a durable,
billing-grade outbox can be added later without changing the emission sites. Tenant identity lives
in events, never in metric labels (the cardinality invariant). See `docs/deployment.md`.

## Requirements

### Requirement: Per-tenant usage event per execution

The system SHALL emit exactly one `usage`-type event for every request that runs to execution
(any terminal outcome), attributed to the trusted tenant id and plan. The event SHALL carry the
per-request usage dimensions the response `meta` already computes — wall-clock execution time,
per-capability operation counts (the in-engine `http` and `s3` capabilities), request/response byte sizes,
and the terminal outcome. Usage events SHALL NOT be sampled (every execution is metered).

#### Scenario: Executed request emits a usage event

- **WHEN** a trusted-mode request completes execution (success or error)
- **THEN** one `usage` event is emitted carrying the tenant id, plan, outcome, execution time, and per-capability op counts

#### Scenario: Rejected-before-execution request emits no usage event

- **WHEN** a request is rejected at a gate before execution (e.g. quota, authz, suspended)
- **THEN** no `usage` event is emitted (only an `audit` event records the rejection)

#### Scenario: Usage is never a metric label

- **WHEN** usage is attributed to a tenant
- **THEN** the tenant id appears only in the event, never as a Prometheus metric label

### Requirement: Versioned event envelope with a dedup key

Every emitted event (usage or audit) SHALL use a shared, versioned envelope carrying a schema
version, a unique `event_id` (the idempotency/dedup key), a timestamp, the trusted tenant id, the
user id, the plan, the `trace_id`, and the event `type`; the type-specific payload lives in `body`.
The `event_id` SHALL be unique per event so a later durable, deduplicating consumer can be added
without changing the emission sites or the schema.

#### Scenario: Envelope fields present on every event

- **WHEN** any event is emitted
- **THEN** it carries `v`, `event_id`, `ts`, `tenant`, `trace_id`, and `type`, with a unique `event_id`

#### Scenario: Correlation with the request trace

- **WHEN** a request emits a usage and/or audit event
- **THEN** each event's `trace_id` equals the request's `meta.trace_id`

### Requirement: Non-blocking, fail-open emission

Event emission SHALL NOT unboundedly block or fail the request path. The system SHALL maintain two
isolated bounded channels: a **precious** channel carrying `usage` and `audit` events, and a
**separate** lossy channel carrying diagnostic `log` events, so log volume can never induce a
usage/audit loss.

For the precious usage/audit channel, emission SHALL be *bounded block-with-timeout*: the emitter
SHALL briefly wait for channel capacity up to a small, configurable timeout, and SHALL count a
dropped event ONLY if the channel is still saturated when that timeout expires. A usage/audit event
SHALL NOT be dropped merely because the channel is momentarily full. The precious channel SHALL be
sized generously so that, under normal load, the timeout path is effectively unreachable. Every
dropped usage/audit event SHALL increment a dropped-events counter that is intended as an SLO /
alerting signal (a genuine revenue or compliance leak), not a routine occurrence.

For the diagnostic `log` channel, emission SHALL remain best-effort: under backpressure log events
are dropped immediately (not awaited) and a separate log-dropped counter is incremented.

When event emission is disabled or unconfigured, request handling SHALL be unaffected and no events
SHALL be produced. On graceful shutdown, the precious usage/audit channel SHALL be flushed before
exit (the writer drains its remaining buffered events); the log channel is flushed on a best-effort
basis.

Delivery remains at-least-once: the per-event `event_id` is the idempotency key a downstream
consumer uses to deduplicate. No ordering or exactly-once guarantee is provided.

#### Scenario: Momentarily full precious channel does not drop a usage/audit event

- **WHEN** the usage/audit channel is transiently full but drains within the block-with-timeout window
- **THEN** the usage/audit event is enqueued (not dropped) once capacity frees, and the request path is not blocked beyond the small timeout

#### Scenario: Sustained saturation drops and loudly counts a usage/audit event

- **WHEN** the usage/audit channel is still saturated when the block-with-timeout expires
- **THEN** the event is dropped, the usage/audit dropped-events counter increments, and that counter is exposed as an SLO/alerting signal

#### Scenario: Log backpressure never drops a usage/audit event

- **WHEN** the diagnostic `log` channel is saturated and dropping log events
- **THEN** usage/audit events on their separate channel are unaffected and the log-dropped counter (not the usage/audit counter) increments

#### Scenario: Request path is never blocked unboundedly

- **WHEN** the usage/audit channel is saturated for longer than the configured timeout
- **THEN** the emitter stops waiting after the timeout, drops-and-counts the event, and the request completes

#### Scenario: Graceful shutdown flushes the precious channel

- **WHEN** the box shuts down gracefully with buffered usage/audit events still in the precious channel
- **THEN** the writer drains those buffered events to the output stream before the process exits

#### Scenario: Disabled emission is inert

- **WHEN** event emission is disabled in config
- **THEN** requests behave exactly as before and no events are produced
