## REMOVED Requirements

### Requirement: Logical resource names on the egress session
**Reason**: The broker egress session no longer exists; the `fabricd` broker and the `runlet-wire`
protocol are dropped (drop-egress-broker).
**Migration**: Reach services over the SSRF-guarded `http` capability (an allowlisted local service),
or compile a `CapabilityDef` with an in-process backend into your own binary.

### Requirement: Tenant identity carried on the egress session
**Reason**: There is no egress session to carry identity on; tenant identity is the gateway's concern.
**Migration**: The gateway in front of the box forwards whatever identity a downstream service needs
directly to that service.

### Requirement: Actor identity carried on the egress session
**Reason**: There is no egress session to carry identity on.
**Migration**: As above — the gateway forwards actor identity to the services it fronts.

### Requirement: Multitenant path forbids the privilege opt-out
**Reason**: This governed `fabricd`'s credential table, which is out of the project.
**Migration**: None in this repo; privilege policy belongs to whatever service holds the credentials.

### Requirement: Tenant-scoped resource resolution in fabricd
**Reason**: `fabricd` is dropped.
**Migration**: None in this repo.

### Requirement: Box-direct local egress binding
**Reason**: `local_resources` / `BoxEgress` duplicated what `http` to an allowlisted local service
already does, with a second outbound client and boot guard.
**Migration**: Replace `local_resources` + `config.io` with `config.http.allowed_hosts` naming the
local service, and call it with `$std.http` (the same `{action, payload}` body can be POSTed as-is).

### Requirement: Tenant identity carried on the box-direct local egress path
**Reason**: The box-direct path is removed.
**Migration**: Pass any needed identity explicitly in the `$std.http` request, or have the gateway
inject it.

### Requirement: Actor identity carried on the box-direct local egress path
**Reason**: The box-direct path is removed.
**Migration**: As above.

### Requirement: Fail-closed when no egress backend can serve a logical name
**Reason**: With no fallback egress, every capability call routes to its registered backend, and a
capability without a backend is rejected at host construction — the "no backend at request time"
state can no longer occur, so `EGRESS_UNAVAILABLE` is retired.
**Migration**: Clients that matched on `EGRESS_UNAVAILABLE` / HTTP 503 for it can drop that branch.
