## REMOVED Requirements

### Requirement: Statement-timeout clamp (Tier 0)
**Reason**: Stale. The `db` capability and its resource definitions were removed (byo-capabilities / drop-egress-broker), and no code implements `max_statement_timeout_ms` any more.
**Migration**: None in the box. Statement timeouts belong to the database service behind `$std.http` or to an embedder's `CapabilityDef` backend.

### Requirement: Client-side query deadline (Tier 2)
**Reason**: Stale. There is no in-box `db` query to bound. Every outbound call is already bounded by the execution wall-clock deadline (`timeout_ms`).
**Migration**: None. The execution deadline continues to bound `http` and composed-capability calls.

### Requirement: Per-target circuit breaker (Tier 3)
**Reason**: Stale. The `db` connect breaker went with the `db` capability, and the box runs no breaker of its own.
**Migration**: Run connect breakers in the service behind `$std.http`, or in the gateway.
