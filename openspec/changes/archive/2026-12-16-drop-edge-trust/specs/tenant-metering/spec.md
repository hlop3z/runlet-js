## REMOVED Requirements

### Requirement: Per-tenant usage event per execution
**Reason**: drop-edge-trust: billing is out of scope for the box. Per-execution usage stays in the response `meta` (timing, I/O counts) for the gateway to meter, and aggregate usage in Prometheus.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Versioned event envelope with a dedup key
**Reason**: drop-edge-trust: billing is out of scope for the box. Per-execution usage stays in the response `meta` (timing, I/O counts) for the gateway to meter, and aggregate usage in Prometheus.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.

### Requirement: Non-blocking, fail-open emission
**Reason**: drop-edge-trust: billing is out of scope for the box. Per-execution usage stays in the response `meta` (timing, I/O counts) for the gateway to meter, and aggregate usage in Prometheus.
**Migration**: The gateway in front of the box owns this. Run the box behind it with `access_token` set (enforced on non-loopback binds by the exposure boot guard) and pass only `Authorization` and optionally `X-Partition-Key`.
