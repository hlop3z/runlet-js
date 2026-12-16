## MODIFIED Requirements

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
