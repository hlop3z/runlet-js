## ADDED Requirements

### Requirement: Trace-context propagation into logs

The system SHALL read an incoming W3C `traceparent` header on every `/execute` request. When the
header is valid, the system SHALL adopt its trace id as the request's correlation id. When the
header is absent or malformed, the system SHALL generate a fresh unique id. The system SHALL NOT
export spans to a collector, SHALL NOT open any outbound telemetry connection, and SHALL carry no
tracing configuration. The gateway's own tracing owns span export.

#### Scenario: Valid traceparent is adopted

- **WHEN** a request arrives with a valid `traceparent` (`00-<32 hex>-<16 hex>-<2 hex>`, trace id not all zeros)
- **THEN** the request's correlation id equals that trace id

#### Scenario: Missing or malformed traceparent

- **WHEN** a request arrives without a `traceparent`, or with one that is malformed or carries an all-zero trace id
- **THEN** the request is handled normally under a freshly generated correlation id, and no error is returned for the header

#### Scenario: No outbound telemetry

- **WHEN** the box serves any request
- **THEN** it makes no connection to a trace collector, and a config that names one has no effect

## MODIFIED Requirements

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

## REMOVED Requirements

### Requirement: Distributed tracing
**Reason**: OTLP span export is removed (slim-surface). It added a second protocol stack (gRPC/protobuf + the OpenTelemetry SDK) to export one span per request, and that span duplicates the gateway's own.
**Migration**: Trace in the gateway. The box continues the gateway's trace id into `meta.trace_id` and its stdout log line (see "Trace-context propagation into logs"). Drop the `telemetry` config block. It is no longer read.
