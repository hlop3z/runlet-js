## MODIFIED Requirements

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
