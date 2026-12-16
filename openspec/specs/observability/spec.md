# observability Specification

## Purpose

Operational visibility into the running service: a liveness endpoint, a dependency-free Prometheus
metrics endpoint (aggregate counters + latency histograms, **PULL**, bounded labels only — no
identity dimension), and structured JSON logs to stdout. The box exports no spans. It continues an
incoming W3C `traceparent` into its correlation `trace_id`, so a request stays followable across
hops through the gateway's own trace. Every response carries that `trace_id`. Alert guidance: `docs/deployment.md`.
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

### Requirement: Structured logging

The system SHALL emit server-side operational logs as structured JSON to stdout (one object per
event). Each request's log line SHALL include that request's correlation `trace_id`, so logs
correlate with the response `meta.trace_id` and with the gateway's trace when a `traceparent` was
propagated. Stdout is the only log transport. Script diagnostic entries (`log.*`) are returned in
the response, not written to this stream. Secrets and edge credentials SHALL be redacted.

#### Scenario: Structured JSON with trace correlation

- **WHEN** any request is logged server-side
- **THEN** the log line is a JSON object containing the `trace_id` that matches the response `meta.trace_id`

#### Scenario: The bearer token is never logged

- **WHEN** a request carrying `Authorization: Bearer <token>` is logged server-side
- **THEN** the token value does not appear in any log line

### Requirement: Correlation id on every response

The system SHALL include a `meta.trace_id` on every response and log it server-side with the
raw cause, so one id correlates a response with the server logs. When a valid W3C `traceparent`
is present, `meta.trace_id` SHALL be the propagated trace id. Otherwise it SHALL be a generated
unique id.

#### Scenario: Trace id correlation

- **WHEN** any request completes (success or error)
- **THEN** `meta.trace_id` is present and the same id appears in the server-side log for that request

#### Scenario: Propagated trace id from the edge

- **WHEN** a request carries a valid `traceparent`
- **THEN** `meta.trace_id` equals the propagated trace id, so the response ties back to the edge-originated trace

### Requirement: Trace-context propagation into logs

The system SHALL read an incoming W3C `traceparent` header on every `/execute` request. When the
header is valid, the system SHALL adopt its trace id as the request's correlation id. When the
header is absent or malformed, the system SHALL generate a fresh unique id. The system SHALL NOT
export spans to a collector, SHALL NOT open any outbound telemetry connection, and SHALL carry no
tracing configuration. The gateway's own tracing owns span export.

A `traceparent` SHALL be valid only when all of the following hold:
- it is `-`-separated, with a 2-hex-digit `version`, a 32-hex-digit `trace-id`, a 16-hex-digit
  `parent-id` and a 2-hex-digit `trace-flags`, in that order;
- every hex digit is lowercase (`0-9a-f`);
- `version` is not `ff`;
- for `version` `00` there are exactly four fields; for a higher version, extra trailing fields are
  allowed and ignored;
- neither `trace-id` nor `parent-id` is all zeros.

The adopted correlation id SHALL be the `trace-id` field exactly as received (32 lowercase hex).
`tracestate` SHALL be ignored.

#### Scenario: Valid traceparent is adopted

- **WHEN** a request arrives with a valid `traceparent` (`00-<32 hex>-<16 hex>-<2 hex>`, trace id not all zeros)
- **THEN** the request's correlation id equals that trace id

#### Scenario: Missing or malformed traceparent

- **WHEN** a request arrives without a `traceparent`, or with one that is malformed or carries an all-zero trace id
- **THEN** the request is handled normally under a freshly generated correlation id, and no error is returned for the header

#### Scenario: Uppercase hex is rejected

- **WHEN** a request arrives with a `traceparent` whose trace id or parent id contains an uppercase hex digit
- **THEN** the request is handled under a freshly generated correlation id

#### Scenario: All-zero parent id is rejected

- **WHEN** a request arrives with a `traceparent` whose `parent-id` is sixteen zeros
- **THEN** the request is handled under a freshly generated correlation id

#### Scenario: Forbidden or malformed version is rejected

- **WHEN** a request arrives with a `traceparent` whose version is `ff`, or whose version is `00` with more than four fields, or whose fields have the wrong length
- **THEN** the request is handled under a freshly generated correlation id

#### Scenario: Future version with extra fields is accepted

- **WHEN** a request arrives with a `traceparent` of version `01` carrying a valid trace id, parent id and flags followed by an extra field
- **THEN** the request's correlation id equals that trace id

#### Scenario: No outbound telemetry

- **WHEN** the box serves any request
- **THEN** it makes no connection to a trace collector, and a config that names one has no effect
