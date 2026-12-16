## Context

The box reaches the outside world three ways today: in-engine `http`/`s3`, in-process `CapabilityDef`
backends through the capability mux, and out-of-process egress (a broker session over UDS or QUIC to
`fabricd`, or box-direct HTTP to `local_resources`). The out-of-process path drives a shared crate
(`runlet-wire`) that is also a cross-repo contract, a second transport stack (`quinn` + pinned
self-signed certs), per-request session setup in three handler paths (`/execute`, batch items,
batch lifecycle), identity forwarding (`WireInit`), a fail-closed `EGRESS_UNAVAILABLE` branch, and
driver-kind metric plumbing (`BackendMetrics`).

`fabricd` is being dropped, and a gateway will sit in front of the box. The stock server builds its
host with `LogicHost::new` and registers **no** `CapabilityDef`, so in the server, `config.io` only
ever served broker or box-direct names.

Footprint survey (this change's scratch notes, not repeated here) confirmed:
- every `CapabilityDef` call reaches Rust via `$std.io` → native `__io` → `CapabilityRegistry::dispatch`
  → `Egress::call`.
- `runlet-wire`'s `breaker.rs` has no users.
- `ct_eq` has one user outside wire: the edge bearer-token check (`handler/gates.rs`).

## Goals / Non-Goals

**Goals:**
- Remove every out-of-process egress path and its config, transport, contract crate and docs.
- Keep `CapabilityDef` (extension path b) working exactly as today for embedders, minus fallback.
- Keep the build `ring`-free and the deterministic-only core build (`--no-default-features`) linking
  no network I/O.
- Leave CI green: clippy gauntlet, fmt, unit tests, integration harness, `cargo vet`.

**Non-Goals:**
- Touching `s3` or `/batch` (`slim-capabilities`).
- Removing identity/authz/quota/contract/events/OTel (`drop-edge-trust`). This change only removes
  identity *forwarding*; the fields stay where `authz.rs` reads them.
- Renaming `Egress` / `CapabilitySet.io` (cosmetic churn for embedders; can follow later if wanted).

## Decisions

### D1 — Keep the mux and `$std.io`; remove only the out-of-process paths behind it

`$std.io` + `__io` + `CapabilityRegistry::dispatch` is the one channel every `CapabilityDef` uses, and
it is where the sandbox invariants are enforced centrally (op limit, metering, deadline, SSRF for
`ScriptControlled`, fail-closed). Removing it would force a new private binder and rewrite the kv
example, `std-namespace` spec, and types for no gain.

- **Chosen:** keep it as an in-process-only channel.
- **Alternative:** hide `$std.io` behind a private `__cap(name)` binder. Rejected: this is churn
  without reducing attack surface. `$std.io.call` can only reach registered, enabled backends either
  way, and the stock server exposes no `$std.io` because it enables nothing.

### D2 — No fallback egress; a backend is mandatory per `CapabilityDef`

Remove per-request `Invocation::egress` / `ExecParams.egress` / `MuxCall.fallback`, the builder
`fallback_egress`, and the raw-dispatch-of-unregistered-names branch. Host construction rejects a def
with no backend.

- **Why:** fallback existed only to reach the broker. With it gone, "no backend" becomes a
  construction-time error instead of a runtime `EGRESS_UNAVAILABLE`, which removes a whole runtime
  failure class and its 503 mapping.
- **Alternative:** change `CapabilityDef::new` to take the backend. Rejected for this change: it's a
  larger public API break. The kept `with_backend` plus a build-time check gives the same guarantee.

### D3 — Fold `runlet-wire` into `runlet-core`, then delete the crate

| wire module | fate |
|---|---|
| `egress.rs` (`Egress`, `EgressError`) | move to `runlet-core/src/egress.rs`; drop the wire-only `Serialize`/`Deserialize` derives if unused |
| `errors.rs` (`ErrorOwner`, `Fault`, `DynamicFault`, `__runlet` envelope) | move to `runlet-core/src/errors.rs` |
| `metrics.rs` (`Collector` + helpers) | move into `runlet-core/src/sandbox.rs`; drop unused `op_count` |
| `wire.rs`, `quic.rs` | delete |
| `breaker.rs` | delete (no users); remove `runlet_db_breaker_trips_total` (always 0) |
| `ct.rs` | reimplement in `runlet` on `subtle::ConstantTimeEq` (single caller) |

- **Why:** without a second repo, a separate contract crate is pure overhead.
- **Build-vs-adopt:** for constant-time compare, adopt `subtle`, which is already the implementation.

### D4 — Drop `config.io` from the server request schema

`RequestConfig.io` / `RequestIo` and all session plumbing go. Neither `RequestConfig` nor the
top-level server `Config` denies unknown fields (only the deleted `LocalResource`/`BrokerQuic`
structs did), so a stale `config.io` in a request, or `broker_socket`/`broker_quic`/`local_resources`
in server config, is **silently ignored**. That's safe: nothing can reach out-of-process egress any
more. **No boot warning:** it would need unknown-key capture code just to announce a removal. The
release notes and `docs/deployment.md` carry the migration instead.

### D5 — Identity forwarding removed, identity fields kept

`WireInit` tenant/actor/`principal_kind`/`on_behalf_of` forwarding is deleted with the wire. `identity.rs`,
`contract.rs` and `authz.rs` still consume those fields for gating, so they stay until `drop-edge-trust`.

### D6 — Metrics, meta and events shrink to what the box can produce

`meta.io` keeps `http`/`s3`, plus per-def entries from the registry collector if present today. The
`db`/`mongo`/`mail`/`redis`/`amq`/`auth` keys disappear from `meta.io`, telemetry `io_count`, and the
usage event counters.

## Risks / Trade-offs

- [External embedders importing `runlet_wire::*` break] → Unavoidable with a crate deletion. Same type
  names are re-exported from `runlet_core::{egress, errors}`; note it in `CONSUMER_NOTES.md`.
- [Embedders relying on `fallback_egress`] → Breaking. Migration is to bind the same `Egress` on each
  def via `with_backend`; documented in the capability-registry delta.
- [`cargo vet` fails on now-unused exemptions] → Run `cargo vet prune` (pinned 0.10.2) in the same
  change and commit `supply-chain/` updates.
- [Hidden transitive need for `quinn`'s deps (e.g. `rand`, `socket2`, `time`)] → Let `cargo tree` and
  `cargo vet prune` decide. Don't hand-remove exemptions.
- [Deleting the box-direct integration section loses coverage of local-service egress] → The `http`
  local-allowlist path is already covered by the `api` section against local `httpbin`.
- [Large diff touching three handler paths] → Remove in dependency order (handlers → config → crates)
  so each step compiles. Run `task clippy` iteratively (a hard error masks later passes).

## Migration Plan

Pre-1.0 and self-hosted, so there are no deprecation windows: one breaking release. Operators remove
`broker_socket` / `broker_quic` / `local_resources` from server config (ignored if left in, per D4),
and replace any `local_resources` binding with an `http.allowed_hosts` entry. Rollback = revert the merge.

## Open Questions

None. The unknown-key posture is resolved in D4.
