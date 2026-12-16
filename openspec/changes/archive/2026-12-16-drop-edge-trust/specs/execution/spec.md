## MODIFIED Requirements

### Requirement: Per-request isolation and sandbox limits

Each execution SHALL run in a fresh QuickJS context with no global scope leaking between
requests, under operator-configured memory, stack, wall-clock timeout, and operation-count
limits, with `eval` and `Proxy` removed before the handler runs. Any cross-request compilation
or bytecode cache of handler source SHALL be namespaced by the request's resolved partition key,
so identical source submitted under different partition keys never shares a cache entry (no
cross-partition dedup or compile-timing leak). Requests with no partition key share the default
namespace.

The engine MAY precompile the **injected framework and value-util surface** (the standard
library scaffolding, bridges, capability wrappers, and value-util wrappers it injects into every
context) to bytecode once and load that bytecode into each fresh context. Such precompiled
injected code SHALL be reused as **compiled code only, never as retained state**: every execution
still receives a fresh context whose global scope reflects no prior request. Because the injected
surface is operator-fixed and identical for all callers, its bytecode is NOT partition-scoped and
carries no per-partition or per-request data — only submitted *handler* source remains subject
to the partition-namespaced cache rule above.

A wall-clock `TIMEOUT` SHALL take its `retryable` value from the operator-configured
`timeout_retryable` flag (default `true`), because the engine cannot distinguish a transient
slow-dependency stall (retrying helps) from a slow algorithm (retrying wastes budget); it
projects `false ⇒ 422` (park), `true ⇒ 503` (retry). `MEMORY_LIMIT` and `max_ops` are
deterministic for a given `(script, input)` — the same request hits the same limit every time —
so they SHALL be non-retryable (`422`) regardless of the flag.

#### Scenario: No cross-request global leakage

- **WHEN** one request mutates global scope
- **THEN** a subsequent request observes a clean global scope

#### Scenario: Precompiled injected surface does not leak state across requests

- **WHEN** a request mutates a global or a prototype reachable through the injected framework/value-util surface, and a subsequent request runs against a context built from the same precompiled injected bytecode
- **THEN** the subsequent request observes the pristine injected surface, identical to a context parsed fresh from source (bytecode reuse restores compiled code, not the prior request's mutations)

#### Scenario: Wall-clock timeout

- **WHEN** a handler runs past the configured `timeout_ms`
- **THEN** execution is interrupted and the response error code is `TIMEOUT`

#### Scenario: Timeout retryability follows config

- **WHEN** a handler hits `TIMEOUT`
- **THEN** the error's `retryable` equals `config.timeout_retryable` (default `true`), and the status is `503` (with `Retry-After`) when `true` or `422` when `false`

#### Scenario: Memory and op-limit failures always park

- **WHEN** a request hits `MEMORY_LIMIT` or a `max_ops` operation cap
- **THEN** the error is non-retryable and the status is `422`, regardless of `config.timeout_retryable`

#### Scenario: Operation cap

- **WHEN** a handler exceeds `max_ops` external operations
- **THEN** the offending capability call fails with an operation-limit error

#### Scenario: Compilation cache does not cross partitions

- **WHEN** two requests with different partition keys submit byte-identical source
- **THEN** each compilation is cached under its own partition namespace and neither observes the other's cache entry

## REMOVED Requirements

### Requirement: /execute response carries a gateway-gated diagnostic logs channel
**Reason**: drop-edge-trust removes trusted mode and the `capture` header that gated this field. Replaced by an ungated logs channel.
**Migration**: The `logs` field is now present whenever the handler logged anything (see "/execute response carries the diagnostic logs channel"). A gateway that must not expose logs to an end user strips the field.

## ADDED Requirements

### Requirement: /execute response carries the diagnostic logs channel

The `/execute` response SHALL carry a top-level `logs` list of the structured diagnostic entries
captured for the request whenever at least one entry was recorded, and SHALL omit the field when
none was. When present it SHALL appear on **both** the success and error paths
(capture-on-failure), bounded by the per-execution log limits. The field is additive: the existing
`data`, `error`, `meta`, and `effects` fields and the HTTP status-class projection are unchanged,
and a handler that never logs at or above the floor SHALL receive a response identical to the prior
`{data, error, meta, effects?}` contract. No request header or caller flag is needed to receive
logs.

#### Scenario: A run that logs surfaces its logs

- **WHEN** a handler calls `log.info(...)` and returns normally
- **THEN** the 2xx response carries a `logs` list including that entry, alongside the usual `data`/`error`/`meta`

#### Scenario: A failing run surfaces the partial trail

- **WHEN** a handler logs and then produces an error
- **THEN** the non-2xx response still carries the entries logged before the failure

#### Scenario: A run that never logs omits the field

- **WHEN** a handler records no log entries
- **THEN** the response has no `logs` field and is otherwise identical to the prior `{data, error, meta, effects?}` contract
