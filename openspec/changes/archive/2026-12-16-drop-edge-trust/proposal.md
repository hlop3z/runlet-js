## Why

The box re-implements the gateway's job. Trusted-identity mode, the signed identity contract,
member authz, the principal-kind gate, per-tenant plan quota, and the per-tenant usage/audit/log
event streams all decide *who* a caller is, *what they may do*, *how much*, and *where their data
goes*. A gateway sits in front of the box and owns those decisions. Behind a bearer token on a
non-public network every header comes from that gateway, so the "trusted" machinery is a second,
drifting copy of gateway policy. It is also the most fragile code in the box: security-critical,
configuration-heavy, and partly untested end to end (the signed-contract positive path has no live
signer).

This is **part 2 of 3** of the lean-down (`drop-egress-broker` → `drop-edge-trust` →
`slim-capabilities`). The rule it enforces: **the box knows nothing about tenants or users. It runs
scripts safely and fairly and reports everything; the gateway disposes.**

## What Changes

- **BREAKING** Remove trusted-identity mode: `identity.rs`, the `config.trusted` section and its
  header names, anonymous/suspended/acting-org rejection, `RunMode` (live/test) and the `capture`
  flag.
- **BREAKING** Remove the signed identity contract: `contract.rs`, JWKS fetch, ES256 verification,
  claim/version/freshness checks, and the `config.trusted.contract` sub-mode. Drops the `reqwest`
  and `jsonwebtoken` dependencies from `runlet`.
- **BREAKING** Remove coarse member-capability authz (`authz.rs`) and the box-wide principal-kind
  admission gate.
- **BREAKING** Remove per-tenant plan quota (`quota.rs`) and its config.
- **BREAKING** Remove per-tenant events entirely (`events.rs`, `config.events`): the `usage` and
  `audit` streams, the per-tenant diagnostic-log stream, their bounded channels, and the
  `runlet_events_dropped_total` / `runlet_log_events_dropped_total` series. Usage stays observable
  from the response `meta` and Prometheus.
- **BREAKING** Remove the boot guards that only existed for the above
  (`check_trusted_isolation`, `check_principal_kind_admission`, `check_contract_config`).
  `check_exposure` (no token on a non-loopback bind ⇒ refuse to start) stays and is the box's one
  exposure guard.
- **BREAKING** `/execute` always surfaces captured script logs as a top-level `logs` list when
  non-empty, on both the success and error paths, just like `effects`. There is no capture header;
  the gateway decides whether to forward, store or drop them. `/batch` items keep their current
  behavior (no logs).
- The per-request log-level floor override moves from a trusted header to a plain optional
  `log_level` request body field (the configured floor stays the default).
- `X-Partition-Key` (header precedence over the `partition` body field) becomes the **only**
  fairness and handler-bytecode-cache namespace key. It stays optional; a missing key uses a shared
  default bucket.
- `/batch` items and lifecycle phases keep the per-invocation size limits, admission and fairness,
  but lose the per-item authz, quota and event gates.
- OTLP spans keep the trace continuation and outcome but no longer carry tenant/user/plan
  attributes. Prometheus `/metrics` and stdout JSON operational logs are unchanged.
- Delete the trusted/contract/events sections of the integration harness, and
  `docs/design/multitenant-trust.md` and `docs/design/nexus-upstream-requirements.md`; rewrite
  README, `docs/`, and CLAUDE.md for the gateway-owns-policy model.

## Capabilities

### New Capabilities
<!-- none -->

### Modified Capabilities
- `tenant-identity`: every requirement removed (trusted ingress, contract-derived identity,
  anonymous/suspended rejection, acting-org assurance, trusted-headers boot guard, member authz,
  principal-kind admission).
- `identity-contract-verification`: every requirement removed.
- `tenant-quota`: every requirement removed.
- `tenant-audit`: every requirement removed.
- `tenant-metering`: every requirement removed.
- `diagnostic-logging`: the per-tenant log stream and gateway sink policy are replaced by "logs are
  returned to the caller"; the level floor gains a per-request override.
- `execution`: the `logs` response field is always present when non-empty (no gateway gating); the
  handler-bytecode cache is namespaced by partition key instead of trusted tenant.
- `batch-execution`: per-item and lifecycle gates drop authz, quota and events.
- `resilience`: per-partition fairness is keyed only by the caller-supplied partition key.
- `observability`: spans no longer carry identity attributes; structured-logging rules drop the
  trusted-identity clause.

## Impact

- **Code:** `crates/runlet/src/` loses `identity.rs`, `contract.rs`, `authz.rs`, `quota.rs`,
  `events.rs`, and the trusted guards in `config/`. `handler/` (`gates.rs`, `mod.rs`,
  `batch_items.rs`, `lifecycle.rs`, `types.rs`, `telemetry.rs`) is simplified, and the
  trusted-pipeline / log-mirror tests are deleted or rewritten. `runlet-core` is untouched.
- **API:** the `/execute` response gains an ungated `logs?` field; the request gains optional
  `log_level`. Trusted `x-runlet-*` headers and `x-identity-contract` are ignored.
- **Config:** the `trusted` (incl. its nested `quota` / `contract`) and `events` sections are
  removed; a config still carrying them must fail to load rather than silently run policy-free.
- **Dependencies:** `reqwest` and `jsonwebtoken` leave `runlet` (supply-chain: re-run `cargo vet`).
- **Deployment:** the box's safety relies on the bearer token plus network placement behind the
  gateway. The gateway must strip or own identity, authz, quota, billing and log routing.
