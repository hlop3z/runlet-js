## MODIFIED Requirements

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
