## Why

The box carries a whole out-of-process egress stack: a broker session over UDS or QUIC, a box-direct
`local_resources` path, a cross-repo wire contract (`runlet-wire`), and the `fabricd` sibling repo it
serves. That stack is most of the project's moving parts, and it serves a multi-tenant
credential-broker story that has no user. `fabricd` is being dropped. Without it, all of that
machinery only adds fragility: a second transport and crypto surface (`quinn`), a contract to keep
in lockstep across repos, and more failure modes to fail closed on.

This is **part 1 of 3** of the lean-down (`drop-egress-broker` → `drop-edge-trust` →
`slim-capabilities`). It goes first because most other cuts depend on it.

## What Changes

- **BREAKING** Remove the broker egress path: `broker.rs` (UDS and QUIC sessions, `BoxAuth`, cert
  pinning) and the `broker_socket` / `broker_quic` server config.
- **BREAKING** Remove box-direct egress: `local_io.rs` (`BoxEgress`), the `local_resources` server
  config, the `Config::check_local_resources` boot guard, and core's now-unused
  `check_local_egress_url`.
- **BREAKING** Remove the per-request `config.io` allowlist from the `/execute` and `/batch` request
  schema. The stock server registers no capabilities, so `config.io` only ever named broker or
  box-direct resources.
- **BREAKING** Remove the `EGRESS_UNAVAILABLE` error code and its `503` mapping. Fallback egress is
  removed (per-request `Invocation::egress` and builder `fallback_egress`), so every capability call
  reaches the registered capability's own backend, and a `CapabilityDef` without a backend is
  rejected when the host is built.
- **BREAKING** Delete the `runlet-wire` crate. Fold the parts still in use (the `Egress` port and
  `EgressError`, the error taxonomy and `__runlet` envelope, the metric `Collector`) into
  `runlet-core`. Delete the wire protocol and framing, `quic.rs`, the per-driver `*Metric` /
  `BackendMetrics` / `MeteredEgress` types, and the unused `CircuitBreaker`. Move the edge
  constant-time compare into `runlet` on `subtle`.
- Stop forwarding tenant, actor, `principal_kind` and `on_behalf_of` downstream (`WireInit`). The
  fields stay where the authz gate still reads them; they leave in `drop-edge-trust`.
- Remove the always-zero `runlet_db_breaker_trips_total` series and the driver-kind
  (`db`/`mongo`/`mail`/`redis`/`amq`/`auth`) keys from `meta.io`, telemetry and usage counts.
- Delete `examples/go-quic-broker` and `examples/python-fastapi-box-direct`, the `fabricd` service
  in `container/`, the box-direct section of the integration harness, and the broker-based stress
  scripts.
- Delete `docs/design/resource-egress.md` and `docs/design/network-fabric.md`, and rewrite the docs,
  README and CLAUDE.md for the two-path extension model: `http` to an allowlisted local service, or
  your own `CapabilityDef`.
- **Kept:** the capability mux and `$std.io`, as the in-process channel a composed `CapabilityDef`
  wrapper rides. It reaches only registered backends, and the stock server exposes no `$std.io`.

## Capabilities

### New Capabilities
<!-- none -->

### Modified Capabilities
- `capability-registry`: registration no longer depends on per-request `config.io`; routing has no
  fallback egress and a backend is mandatory; the built-in set and extension model shrink from
  three paths to two (no broker, no box-direct).
- `tenant-egress`: every requirement removed (logical names on the egress session, tenant and actor
  identity on the session, the privilege opt-out guard, fabricd tenant-scoped resolution, box-direct
  binding, and fail-closed `EGRESS_UNAVAILABLE`).
- `observability`: drop the broker-runtime breaker-trips series and the `fabricd` counters scenario.

## Impact

- **Crates:**
  - `crates/runlet-wire` is deleted.
  - `runlet-core` gains `egress.rs`, `errors.rs` and the collector code (no longer re-exports), and
    loses fallback routing.
  - `runlet` loses `broker.rs`, `local_io.rs`, the session setup in `handler/{mod,lifecycle,batch_items}.rs`,
    `RequestIo`, `session_error_envelope` and the egress metrics.
- **Dependencies:**
  - Removed: `quinn` (and `quinn-proto`/`quinn-udp`), `rcgen`, and runlet's `hex`.
  - `subtle` moves to `runlet`.
  - `rustls` and `aws-lc-rs` stay for `reqwest` and `jsonwebtoken`; `ring` is still absent.
  - `supply-chain/` exemptions need `cargo vet prune`.
- **Public API (`runlet-core`):**
  - `runlet_wire::*` paths go away; the types used by `CapabilityDef` move to `runlet_core::egress`
    and `runlet_core::errors`.
  - `fallback_egress` and `Invocation::egress` are removed.
  - The `kv-capability` and `runlet-bench` mux bench are updated.
- **Wire/API for clients:** `config.io`, `broker_*` and `local_resources` are no longer accepted, and
  `EGRESS_UNAVAILABLE` is never returned.
- **Out of scope:** `s3` and `/batch` (handled in `slim-capabilities`); identity, authz, quota,
  contract, events, OTel and the `tenant-metering` spec text (handled in `drop-edge-trust`).
