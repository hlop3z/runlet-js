## REMOVED Requirements

### Requirement: Per-tenant audit event per request
**Reason**: drop-edge-trust: with no box-side identity or authz there is nothing to audit per tenant; the gateway audits its own allow/deny decisions.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Attributed, reasoned events replace the blind reject counter
**Reason**: drop-edge-trust: with no box-side identity or authz there is nothing to audit per tenant; the gateway audits its own allow/deny decisions.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Identity is not leaked beyond attribution
**Reason**: drop-edge-trust: with no box-side identity or authz there is nothing to audit per tenant; the gateway audits its own allow/deny decisions.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.
