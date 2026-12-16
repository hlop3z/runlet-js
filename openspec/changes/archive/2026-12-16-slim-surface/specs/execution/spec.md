## MODIFIED Requirements

### Requirement: Single execution endpoint

The system SHALL expose `POST /execute` as the only execution endpoint, accepting a JSON body and
returning a JSON `{data, error, meta}` envelope. No other execution endpoint exists. In
particular, `POST /batch` SHALL NOT be routed.

#### Scenario: Successful execution

- **WHEN** a request supplies a handler that returns `json(value, null)`
- **THEN** the response is HTTP 200 with `data` set to `value`, `error` null, and a `meta` object

#### Scenario: Response always carries the envelope shape

- **WHEN** any request to `/execute` completes (success or failure)
- **THEN** the response body has exactly the keys `data`, `error`, and `meta`

#### Scenario: No batch endpoint

- **WHEN** a client sends `POST /batch`
- **THEN** the server responds `404` and executes nothing

### Requirement: System-error taxonomy

On a system-generated failure the `error` SHALL be a structured envelope
(`{type, source, code, message, retryable, owner, details?, debug?}`) the client can branch on
without parsing strings. The HTTP status carrying that envelope SHALL be the projection of its
`(success, retryable)` (see the status-projection requirement), so the status line and the
envelope never contradict each other. Operator-owned non-retryable misconfiguration
(`AUTH_REQUEST`, `RESOURCE_KIND_MISMATCH`) SHALL return `409`, a `4xx` (park), because retrying
an unchanged misconfiguration cannot succeed even though the fix is the operator's.

#### Scenario: Classified engine errors

- **WHEN** execution fails for a known reason (syntax, missing handler, unresolved import, timeout, memory, malformed response, internal)
- **THEN** the error carries a stable `code` (e.g. `SYNTAX_ERROR`, `HANDLER_NOT_DEFINED`, `MODULE_NOT_FOUND`, `TIMEOUT`, `MEMORY_LIMIT`, `MALFORMED_RESPONSE`, `INTERNAL`) with an `owner` and `retryable` hint

#### Scenario: Uncaught handler throw

- **WHEN** the handler throws an error that is not a tagged capability error
- **THEN** the error is classified as a script error owned by the developer

#### Scenario: Status agrees with the envelope

- **WHEN** any system-generated error is returned
- **THEN** the HTTP status class matches the envelope's `retryable` (`5xx` when `true`, `4xx` when `false`)

#### Scenario: Operator misconfiguration parks at 409

- **WHEN** a request fails with an operator-owned non-retryable code (`AUTH_REQUEST`, `RESOURCE_KIND_MISMATCH`)
- **THEN** the response status is `409`
