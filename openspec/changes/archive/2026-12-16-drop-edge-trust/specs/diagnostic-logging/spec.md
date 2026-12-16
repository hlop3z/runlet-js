## MODIFIED Requirements

### Requirement: A level floor filters below-threshold calls cheaply

The system SHALL apply a minimum level, ordered `trace < debug < info < warn < error`. The floor
SHALL be the operator-configured level unless the request supplies a valid optional `log_level`
override, which SHALL apply to that request only. A call below the floor SHALL be discarded without
recording an entry and without evaluating or serializing its properties, so a suppressed call is
inexpensive.

#### Scenario: A below-floor call records nothing

- **WHEN** the floor is `info` and a handler calls `log.debug("x", { costly: expensive() })`
- **THEN** no entry is recorded

#### Scenario: An at-or-above-floor call is recorded

- **WHEN** the floor is `info` and a handler calls `log.warn("careful")`
- **THEN** an entry is recorded at level `warn`

#### Scenario: A per-request override lowers the floor for that request only

- **WHEN** the configured floor is `info` and a request sets `log_level: "debug"` and its handler calls `log.debug("x")`
- **THEN** that request records the entry, and a later request without the override records no `debug` entries

#### Scenario: An invalid override is rejected before execution

- **WHEN** a request sets `log_level` to a value that is not a level name
- **THEN** the request is rejected as invalid input and the handler does not run

## REMOVED Requirements

### Requirement: Always-on delivery to an isolated, lossy tenant stream
**Reason**: drop-edge-trust removes the per-tenant event streams. Where logs go is gateway policy.
**Migration**: Read the `logs` list from the `/execute` or `/batch` response (see `execution`) and route it from the gateway.

### Requirement: Sink selection is platform policy, never script- or caller-controlled
**Reason**: The box has a single sink: logs are returned to the caller, which is the gateway. Routing beyond the response is the gateway's decision. The script still cannot select a sink, since the `log` API exposes none.
**Migration**: None for scripts. A gateway that relied on the `capture` header should forward or drop the always-present `logs` field instead.
