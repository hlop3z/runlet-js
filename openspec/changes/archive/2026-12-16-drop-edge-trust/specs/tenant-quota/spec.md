## REMOVED Requirements

### Requirement: Per-tenant plan-gated usage limits
**Reason**: drop-edge-trust: plan-gated usage limits are gateway policy.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Fail-closed default for unknown plans
**Reason**: drop-edge-trust: plan-gated usage limits are gateway policy.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Per-tenant usage accounting
**Reason**: drop-edge-trust: plan-gated usage limits are gateway policy.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.
