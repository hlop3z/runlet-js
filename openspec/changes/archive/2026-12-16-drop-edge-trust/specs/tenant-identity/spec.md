## REMOVED Requirements

### Requirement: Trusted identity ingress
**Reason**: drop-edge-trust: caller identity and authorization are gateway policy; the box no longer derives or enforces identity.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Identity from the verified contract
**Reason**: drop-edge-trust: caller identity and authorization are gateway policy; the box no longer derives or enforces identity.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Reject anonymous and suspended principals
**Reason**: drop-edge-trust: caller identity and authorization are gateway policy; the box no longer derives or enforces identity.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Acting-org assurance is mandatory in trusted mode
**Reason**: drop-edge-trust: caller identity and authorization are gateway policy; the box no longer derives or enforces identity.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Trusted-headers boot guard
**Reason**: drop-edge-trust: caller identity and authorization are gateway policy; the box no longer derives or enforces identity.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Coarse member capability authorization
**Reason**: drop-edge-trust: caller identity and authorization are gateway policy; the box no longer derives or enforces identity.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Box-wide principal-kind admission
**Reason**: drop-edge-trust: caller identity and authorization are gateway policy; the box no longer derives or enforces identity.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.
