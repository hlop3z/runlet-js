## Context

`runlet` (the HTTP front) has two request pipelines layered on the same core. The single-tenant
path uses bearer token, then `X-Partition-Key` fairness, then execute. The trusted path, gated by
`config.trusted`, adds identity resolution from trusted headers or a verified ES256 contract,
anonymous/suspended rejection, principal-kind admission, member authz, plan quota, per-tenant
usage/audit/log events, and identity-keyed fairness and cache namespacing. Five boot guards police
the trusted configuration.

A gateway in front of the box owns caller identity, authorization, quota, billing and log routing.
This change deletes the trusted pipeline and keeps the single-tenant one, adding one thing: script
logs are always returned in the `/execute` response.

Most of the post-change behavior already exists as the non-trusted branch:

- `resolve_partition(None, caller_asserted)` already uses `X-Partition-Key` and then the `partition`
  body field.
- `cache_ns = partition` is already the non-trusted cache namespace.
- `Invocation::log_level` already exists in `runlet-core` (`host.rs`); only its source changes, from
  a trusted header to a body field.
- `check_exposure` already refuses a non-loopback bind with no `access_token`.

`runlet-core` code is untouched. Only its doc comments that mention "the trusted gateway" change.

## Goals / Non-Goals

**Goals:**
- One request pipeline with no identity concept in the box.
- Delete `identity.rs`, `contract.rs`, `authz.rs`, `quota.rs`, `events.rs`, and the trusted guards
  and gates, along with their tests and the `reqwest` and `jsonwebtoken` deps.
- `/execute` returns `logs` whenever entries were captured, and takes `log_level` from the body.
- An operator whose config still has a removed section learns about it at startup.

**Non-Goals:**
- No changes to `runlet-core`, the capability model, `http`/`s3`, or `/batch` semantics beyond
  removing gates. That's step 3 (`slim-capabilities`).
- No new logs field on `/batch` items. They keep not surfacing logs.
- No replacement event stream, billing outbox, or log shipper. These are the gateway's job.
- No change to `/metrics`, `/health`, or the bearer-token comparison.

## Decisions

### D1 — Delete the trusted pipeline outright; do not keep it behind a flag

- **Chosen:** remove the modules, config sections and code paths.
- **Alternative:** keep trusted mode as an opt-in feature (it is already off by default).
  Rejected: an unused security path still has to be audited, linted, configured and tested,
  and its signed-contract positive path was never tested end to end. The lean-down rule is
  "remove features, not add". A future need is served by the gateway.

### D2 — Fail loudly on removed config sections

The server `Config` doesn't reject unknown fields, so a leftover `trusted:` block (which
nests `quota` and `contract`) or `events:` block would be silently ignored. An operator could then believe the box still enforces
identity or quota when it enforces nothing.

- **Chosen:** at load, refuse to start when any of the removed top-level keys (`trusted`, `events`) is
  present. The error names the key and says the gateway now owns that responsibility.
  This is implemented as a pre-deserialize check of the raw JSON object's keys.
- **Alternative A:** `#[serde(deny_unknown_fields)]` on the whole server `Config`. Stricter and
  simpler in principle, but it is a separate behavior change that would also reject any harmless
  extra key operators carry today. It's out of scope here and can be adopted later on its own.
- **Alternative B:** log a warning and continue. Rejected: a startup warning about a missing
  security control is easy to miss. It should fail closed.

- **Consequence (found during apply):** the kept SSRF-relaxation guard (`check_ssrf_relaxation`)
  read `trusted.assert_network_isolation`. That flag moves to a top-level `assert_network_isolation`
  with the same meaning ("only the gateway can reach this bind"), and the `trusted` rejection
  message tells the operator to move it.

### D3 — Logs: ungated, response-only

- **Chosen:** `Outcome.logs` is serialized into the `/execute` response as `logs` whenever it is
  non-empty, on both paths. The `capture` flag, `RunMode`, the log mirror gating and the
  `EventBody::Log` stream are removed.
- **Why:** this is the same contract as `effects` ("logic proposes, host disposes"). The volume is
  already bounded (`max_log_entries` 256, `max_log_total_bytes` 1 MB), and the level floor
  (default `info`) controls what is produced. The caller is always the gateway, so a "trusted"
  capture header adds nothing.
- **Alternative:** keep a plain `X-Runlet-Capture` header. Rejected: it's an extra switch
  whose only job is to save response bytes the gateway can drop itself.
- **Cost:** responses grow for handlers that log at or above the floor. This is accepted, and the
  operator can raise `log_level` in config to suppress it.

### D4 — `log_level` as an optional request body field

Add `log_level: Option<LogLevel>` to the `/execute` request body. It is parsed with the existing
level names, an invalid value is rejected as `MALFORMED_REQUEST` (400) before execution, and it is passed to
`Invocation::log_level`. A body field, not a header, keeps it next to `script`/`context` as part of
the execution request and makes it visible in the documented request schema.

### D5 — Partition is the only namespace; optional, with a shared default

`resolve_partition` loses its identity argument. A missing key yields `None`, which is both the
shared default fairness bucket and the shared default cache namespace (today's single-tenant
behavior). Rejecting a missing key was considered and rejected: it breaks plain `curl` and dev use,
and the gateway always sets the key in production.

### D6 — `/batch` keeps admission and fairness, loses authz, quota and events

`run_batch_item` and `lifecycle.rs` keep: script resolve → size validate → admit (per-partition
then global) → execute. The per-item authz/quota gates and the `emit_denied`/`emit_executed` event
hooks are removed. The batch-level auth check stays.

### D7 — Telemetry keeps spans, drops identity attributes

`handler/telemetry.rs` stops recording tenant/user/plan, and may record the resolved partition.
`telemetry.rs` (the OTLP pipeline) is unchanged.

## Risks / Trade-offs

- [The box can no longer enforce anything about callers on its own] → Safety rests on the bearer
  token (enforced by `check_exposure` on non-loopback binds) and on network placement behind the
  gateway. Document this in `docs/deployment.md` and `docs/security-hardening.md`.
- [A misconfigured gateway forgets `X-Partition-Key`] → All its traffic shares one fairness
  bucket and one handler-cache namespace. That's a fairness problem, not an isolation break:
  contexts are always fresh, and only a compile-timing side channel remains. Documented as a gateway
  contract.
- [Script logs could contain end-user-visible data that a gateway forwards blindly] → It's the
  gateway's routing decision. The docs state that `logs` is diagnostic output for the operator or
  script author.
- [Existing deployments depending on trusted mode] → D2 makes them fail at startup with an
  actionable message instead of silently degrading.
- [Supply-chain lock drift after dropping `reqwest`/`jsonwebtoken` from `runlet`] → Re-run
  `cargo vet prune` and `cargo deny` as part of the change.

## Migration Plan

1. The gateway takes over identity, authz, quota, audit and billing (out of this repo).
2. The gateway sends `Authorization: Bearer <token>` and `X-Partition-Key: <tenant>`, and strips
   or forwards `logs`.
3. Remove `trusted` and `events` from the box config (otherwise the box refuses to start,
   per D2).
4. Rollback means redeploying the previous image with the old config. Nothing is persisted, so
   there is no data migration.

## Open Questions

None. All scope decisions were settled in explore (option A, ungated logs, optional partition key,
delete the principal-kind gate).
