# observability Specification

## Purpose

Operational visibility into the running service across three signals with a hybrid transport: a
liveness endpoint and a dependency-free Prometheus metrics endpoint (aggregate counters + latency
histograms, **PULL**, bounded labels only — no identity dimension), distributed tracing (a span per
request, **OTLP PUSH**, identity as span attributes), and structured JSON logs to stdout — so SLOs
and degraded downstreams are alertable and a single request is followable across hops. Every
response carries a correlation `trace_id`. Alert guidance: `docs/deployment.md`.

## Requirements

### Requirement: Liveness endpoint

The system SHALL expose `GET /health` returning HTTP 200 with body `ok`, with no backend
dependencies (it reflects process liveness, not downstream health).

#### Scenario: Health check

- **WHEN** a client requests `GET /health`
- **THEN** the response is HTTP 200 with body `ok`

### Requirement: Prometheus metrics endpoint

The system SHALL expose `GET /metrics` as dependency-free Prometheus text exposition reporting
process-wide counters and live gauges. All emitted series use the `runlet_` name prefix.

#### Scenario: Execution outcome counters

- **WHEN** executions complete
- **THEN** `runlet_executions_total{outcome}` increments per terminal outcome (`success`, `script_error`, `capability_error`, `timeout`, `memory_limit`, `malformed_response`, `internal_error`)

#### Scenario: Shed-load and rejection counters

- **WHEN** requests are rejected or shed
- **THEN** `runlet_rejections_total` and `runlet_overload_total{scope="global"|"partition"}` increment accordingly

#### Scenario: Bulkhead signals

- **WHEN** the metrics are scraped
- **THEN** `runlet_bulkhead_permits_available` / `runlet_bulkhead_permits_total` report live and configured capacity, and no `runlet_db_breaker_trips_total` series is emitted

#### Scenario: Latency histograms

- **WHEN** executions run
- **THEN** `runlet_execution_duration_seconds` (overall) and `runlet_capability_op_duration_seconds{capability}` (per downstream) are exposed as Prometheus histograms

### Requirement: Distributed tracing

The system SHALL emit an OpenTelemetry span for every `/execute` request, exported to a
collector over OTLP via a batching processor that never blocks the request path (bounded
buffer; spans are dropped, not awaited, under backpressure). The span SHALL carry the request
outcome and MAY carry the resolved partition key as an attribute; it SHALL NOT carry caller
identity (tenant, user, plan), which belongs on the gateway's own spans in the same trace.
Sampling SHALL be parent-based: when a valid W3C `traceparent` is present the box continues that
trace and honors its sampling decision; otherwise the box starts its own root span and applies its
configured sample ratio. Tracing SHALL be configurable (endpoint, sample ratio, on/off); when
disabled or unconfigured, request handling is unaffected.

#### Scenario: Span emitted per execution

- **WHEN** an `/execute` request completes
- **THEN** a span is exported carrying the request outcome and no tenant, user, or plan attribute

#### Scenario: Continues the edge trace when traceparent is present

- **WHEN** a request arrives with a valid W3C `traceparent` header
- **THEN** the box's span is a child of that trace (same trace id) and honors the parent sampling decision

#### Scenario: Starts its own trace when no traceparent

- **WHEN** a request arrives without a `traceparent`
- **THEN** the box starts a new root span and applies its configured sample ratio

#### Scenario: Export never blocks the request path

- **WHEN** the OTLP collector is slow or unreachable
- **THEN** request handling is unaffected and spans are dropped rather than awaited

### Requirement: Structured logging

The system SHALL emit server-side operational logs as structured JSON to stdout (one object per
event), each including the active `trace_id` and `span_id` when a span is in scope, so logs
correlate with traces and the response `meta.trace_id`. Log emission SHALL NOT depend on the
collector being reachable (stdout is the durable path). Script diagnostic entries (`log.*`) are
returned in the response, not written to this stream. Secrets and edge credentials SHALL be
redacted.

#### Scenario: Structured JSON with trace correlation

- **WHEN** any request is logged server-side
- **THEN** the log line is a JSON object containing the `trace_id` that matches the response `meta.trace_id`

#### Scenario: Logging survives a collector outage

- **WHEN** the OTLP collector is unreachable
- **THEN** structured logs are still written to stdout

#### Scenario: The bearer token is never logged

- **WHEN** a request carrying `Authorization: Bearer <token>` is logged server-side
- **THEN** the token value does not appear in any log line

### Requirement: Correlation id on every response

The system SHALL include a `meta.trace_id` on every response and log it server-side with the
raw cause, so one id correlates a response with server logs and (when tracing is enabled) with
the exported trace. When a valid W3C `traceparent` is present, `meta.trace_id` SHALL be the
propagated OpenTelemetry trace id; otherwise it is the id of the box-started root span (or a
generated unique id when tracing is disabled).

#### Scenario: Trace id correlation

- **WHEN** any request completes (success or error)
- **THEN** `meta.trace_id` is present and the same id appears in the server-side log for that request

#### Scenario: Propagated trace id from the edge

- **WHEN** a request carries a valid `traceparent`
- **THEN** `meta.trace_id` equals the propagated trace id, so the response ties back to the edge-originated trace
