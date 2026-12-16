# Deployment & production hardening

runlet is a stateless service: `POST /execute` runs a JS `handler(ctx)` in a
sandboxed QuickJS context and returns `{data, error, meta}`. The box ships **two in-engine
built-ins** — `http` and `s3` — and links no network drivers and holds no backend
credentials. Any other service (a database, cache, queue, mail relay, …) is reached over
`$std.http` to a service you run and allowlist (§5). This guide is the operator's checklist for
running it safely under load. Depth lives in the design notes
([resilience.md](design/resilience.md), [multitenant-trust.md](design/multitenant-trust.md));
this page is the "what to actually set, and why" synthesis.

## First run (Docker)

`/execute` runs caller-supplied code, so the box **fails closed** on an exposed bind with no
auth gate — a bare `docker run ... <image>` refuses to start *by design* (a clear error tells
you why). Supply the gate at run time via the environment; no secret is ever baked into the
image:

```bash
# Real use — authenticate /execute with a bearer token:
docker run -e RUNLET_ACCESS_TOKEN="$(openssl rand -hex 32)" -p 3000:3000 <image>
#   → requests must send `Authorization: Bearer <token>`

# Quickstart / auth terminated upstream (gateway or mesh does authn):
docker run -e RUNLET_ALLOW_UNAUTHENTICATED=1 -p 3000:3000 <image>

curl localhost:3000/health   # → ok
```

Both env vars override whatever a mounted `config.json` sets, so the same image works either
way. For anything past a quickstart, mount a full config over `/app/config.json` and read on.

> **TL;DR checklist** (each expanded below)
>
> - [ ] `access_token` set (or `allow_unauthenticated: true` if auth is genuinely terminated upstream) — runlet refuses to start on a non-loopback bind otherwise.
> - [ ] `debug: false` in production config (it relaxes the SSRF guard — local-testing only).
> - [ ] `error_debug` left `false` (default) at an internet-facing edge (keeps stack/raw out of responses).
> - [ ] `allow_wildcard_hosts` left `false` unless a caller genuinely needs `allowed_hosts: ["*"]` (it collapses the host allowlist to the IP filter alone).
> - [ ] `max_output_size` set in an untrusted-script deployment (caps the handler's returned JSON).
> - [ ] `/metrics` and `/health` reachable only from the pod/mesh, never the public internet.
> - [ ] Bulkhead (`max_concurrent_executions`) set to bound blocking threads and downstream load.
> - [ ] Global per-tenant fairness lives at the gateway; runlet's is a per-pod backstop only.
> - [ ] Backend credentials live **only** in the services you put behind `http` — never in the box's config or the request; secrets via `config.sys`.
> - [ ] Trusted-identity mode only behind the nexus edge: `trusted.assert_network_isolation` asserted **and** enforced out of band with a NetworkPolicy.
> - [ ] k8s: SIGTERM grace ≥ `timeout_ms`, `/health` probes, HPA on CPU or bulkhead headroom.
> - [ ] `task supply-chain` (audit + deny + vet) wired as a CI gate.

## 1. Before you expose it (the non-negotiable gates)

These are the difference between "internal demo" and "safe to point traffic at."

- **Authenticate `/execute` (fail-closed).** The `/execute` caller is trusted — it runs
  arbitrary JS and picks which allowlisted hosts to call — so an unauthenticated reachable port
  is a full compromise (SSRF pivot, use of every service the operator allowlisted). runlet
  **refuses to start** on a non-loopback bind unless you either set `access_token` (a shared
  secret; requests must send `Authorization: Bearer <token>`, constant-time compared) or
  explicitly set `allow_unauthenticated: true` to assert auth is terminated upstream
  (gateway/mesh). `/health` and `/metrics` stay open for probes/scrape. This is defense in
  depth *behind* the gateway, not a replacement for it.
- **`debug: false`.** `debug: true` relaxes the SSRF private-IP block so `http`/`s3` can reach
  localhost/LAN targets — it exists for local testing only. In production it would let a
  script-controlled URL reach your internal network. The default is already `false`; just
  make sure no production `config.json` sets it `true`.
- **`error_debug` at the edge.** `error_debug` (default `false`, secure by default) gates
  whether stack traces and raw driver causes appear in the error envelope's `debug` block.
  Leave it off at any exposed edge so internal detail (hostnames, driver messages) never
  leaves the boundary; set it `true` only on a purely internal service where you want that
  detail inline. The `trace_id` is always present and the raw cause is always logged
  server-side, so support can correlate either way.
- **Scope `/metrics` and `/health`.** Both are unauthenticated, read-only GET endpoints
  (`/metrics` is Prometheus text; see §10). Expose them only to the scrape path / mesh —
  a `NetworkPolicy`, a sidecar, or binding the scrape to the pod IP. Never route them from a
  public ingress.

## 2. Resilience config (map the tiers to knobs)

The full model is [resilience.md](design/resilience.md). The box owns the request-side tiers
(bulkhead, wall-clock, fairness — its `engine` block). Database-side timeouts and connect
breakers belong to whatever service you put behind `http` (§5):

| Knob                                                 | Tier | What it does                                                                                                | Production guidance                                                                                                                                                                                                                                            |
| ---------------------------------------------------- | ---- | ----------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `max_concurrent_executions` (box)                    | 1    | Bulkhead: caps concurrent executions; excess fast-fails `429 OVERLOADED`.                                   | **Set it explicitly.** The default (auto = cores × 16) is high; size it to what your downstream services can absorb. |
| `timeout_ms` (box)                                   | 2    | Wall-clock execution budget; also bounds every outbound `http` call.                                        | The robust backstop for a hung downstream. Keep it tight (a few seconds) — it bounds how long a single request can pin a blocking thread. |
| `max_concurrent_per_partition` / `partition_buckets` (box) | 5 | Per-`X-Partition-Key` concurrency cap — a noisy key fast-fails `429 PARTITION_OVERLOADED` on its own share. | Optional per-pod backstop. **Global** per-tenant fairness is the gateway's job (see §6). `0` = off.                                                                                                                                                            |

## 3. Sizing the sandbox

| Knob                                   | Meaning                                                         | Notes                                                                                                                                                                                                                                        |
| -------------------------------------- | --------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pool_size`                            | Number of pre-warmed runtimes.                                  | `0` = auto (CPU cores). One runtime ≈ one in-flight execution; the bulkhead bounds concurrency above this.                                                                                                                                   |
| `memory_limit`                         | Per-execution heap cap.                                         | Human sizes (`"32mb"`). A fat handler/module eats its own request's budget.                                                                                                                                                                  |
| `max_stack_size`                       | Per-execution stack cap.                                        | Guards runaway recursion.                                                                                                                                                                                                                    |
| `max_script_size` / `max_context_size` | Max bytes for the script and the context payload.               | Validated before execution. `max_context_size` left at `0` auto-derives to `memory_limit / 8`; an explicit value is **capped at `memory_limit / 4`** (the ~4× JSON-parse heap cost), so a max-size context always parses instead of OOM-ing. |
| `max_ops`                              | Cap on total external operations (`http`/`s3`/…) per execution. | Bounds a handler's downstream fan-out.                                                                                                                                                                                                       |
| `max_output_size`                      | Max bytes of JSON the handler may return.                       | `0` = off (bounded by `memory_limit`). Set it for untrusted scripts so one handler can't return a `memory_limit`-sized blob; over-cap fails `OUTPUT_TOO_LARGE` (422).                                                                         |

Sizes accept human-readable byte strings (`"32mb"`, `"1mb"`). The body limit is derived from
`max_script_size + max_context_size`.

## 4. Outbound TLS and the `http` allowlist

Every outbound connection originates from the box's in-engine `http`/`s3` clients, which reuse
the single process-wide `aws-lc-rs` rustls provider — no second crypto stack. For an internal
CA / self-signed cert, mount your CA bundle into the image's trust path.

**The `http` host allowlist.** A request's `allowed_hosts` names the hosts the `http` client may
reach; the SSRF guard additionally blocks any host that resolves to a private/internal IP
(IPv4 **and** IPv6 — loopback, RFC1918, link-local incl. cloud-metadata, ULA, and private v4
smuggled via 6to4/NAT64). The wildcard `allowed_hosts: ["*"]` collapses the allowlist to that
IP filter alone, so it is **ignored unless** `allow_wildcard_hosts: true` is set (and never
honored in `debug` mode). Prefer an explicit host list; reach for the wildcard only when a
trusted caller genuinely needs open egress.

## 5. Reaching databases and other services

The box links no database driver and holds no backend credentials. To give scripts a database,
cache, queue or mail relay, run a small service next to the box that holds the driver and the
credentials, allowlist it by `host:port`, and call it with `$std.http`:

```jsonc
// request config
{ "allowed_hosts": ["localhost:8000"] }
```

```js
function handler(ctx) {
  const r = $std.http.post("http://localhost:8000/orders/get", { id: ctx.id });
  return json(r.data);
}
```

A named `host:port` entry is the one target that bypasses the private-IP block (without
`debug`), and every other `http` guard still applies (redirect re-validation, `max_ops`, the
wall-clock deadline). Database-side timeouts, poolers and connect breakers are that service's
concern, not the box's.

If you embed `runlet-core` as a library instead of running the HTTP server, you can also compile
a driver straight into your own binary as a `CapabilityDef`
([docs/03-capabilities.md](03-capabilities.md)).

> **Migrating from `local_resources` / `broker_socket` / `broker_quic`.** These settings were
> removed. They are ignored if left in config (and `config.io` is ignored in requests). Replace a
> `local_resources` binding `{"pricing": {"url": "http://localhost:8080"}}` with
> `"allowed_hosts": ["localhost:8080"]` and change `$std.io.call("pricing", action, payload)` to
> `$std.http.post("http://localhost:8080", { action, payload }).data` — the same
> `{action, payload}` body the box used to send.

## 6. Multi-tenant fairness under k8s

The per-partition cap (Tier 5) is a **per-pod** control: under N replicas the effective ceiling
is per-pod × N and drifts with the HPA. **Global** per-tenant fairness belongs at the gateway —
the one component with the fleet-wide view (rate limiting, often Redis-backed). The reference
split: **gateway = global per-key policy** (reject over-quota before fan-out); **runlet = per-pod
bulkhead + per-pod partition backstop** for sticky-routing / hot-key / gateway-gap cases. Pass
the key via the `X-Partition-Key` header (it wins over a `partition` body field; both are
caller-set, never script-set) and it's echoed back in `meta.partition`. In trusted-identity
mode (§7) the caller-asserted key is **ignored** — fairness is keyed off the trusted tenant id.

## 7. Trusted-identity mode (multi-tenant behind the nexus edge)

Off by default. Enable the `trusted` block only when the box runs **behind the nexus
edge** — an upstream that authenticates callers and injects identity headers the box then
trusts blindly. Full model: [multitenant-trust.md](design/multitenant-trust.md).

- **The boot guard (do not fight it).** With `trusted.enabled: true` on a non-loopback
  bind, the box **refuses to start** unless `trusted.assert_network_isolation: true`. That
  flag is your assertion — enforced out of band with a k8s `NetworkPolicy` — that only the
  edge can reach the bind. There is no TLS/JWT fallback once headers are trusted, so
  isolation is the whole security story.
- **Headers.** Defaults: `x-workspace-id`, `x-user-id`, `x-user-roles`,
  `x-user-entitlements`, `x-user-suspended`, `x-auth-anonymous`, `x-tenant-plan`,
  `x-tenant-scope`. Every name is overridable under `trusted.headers` so edge↔box drift is
  pinned in one place. The edge must set the scope header to `acting` per request
  (acting-org assurance, N5) — a tenant-scoped request without it is rejected fail-closed.
- **What flips on.** Anonymous and suspended principals are rejected; the caller-asserted
  `X-Partition-Key` is dropped and Tier 5 fairness + the bytecode-cache namespace key off
  the trusted tenant id.
- **Authorization + quota (optional).** `trusted.capability_entitlements` maps a
  capability name (`"http"`/`"s3"`) to the
  entitlement/role a member must hold; an unlisted name is ungated. `trusted.quota` gates
  per-tenant in-flight usage by plan (from
  the plan header): an unknown plan gets the most restrictive configured limit, and an
  **empty** `plans` map while enabled denies everything — fail-closed, never unbounded.
- **Principal-kind admission (optional).** `trusted.allowed_principal_kinds` restricts the
  box to a set of principal kinds (`"user"`/`"apikey"`/`"service"`). Empty (the default)
  admits every kind. When non-empty, a request is admitted only if its verified
  `principal_kind` is in the list; any other kind — **including an absent one** — is
  rejected with `403 PRINCIPAL_KIND_FORBIDDEN`. The intended shape is a **dedicated box per
  kind** (a user-box `["user","apikey"]`, a service-box `["service"]`) that scales and is
  routed independently. Because kind comes **only** from a verified contract, a non-empty
  list **requires `trusted.contract.enabled`** and each entry must be a known kind — the
  boot guard refuses to start otherwise (a typo like `"services"` is a startup error, not a
  silent all-deny). `on_behalf_of` does not promote an api-key to a `user` for this gate.
- Identity rides **spans, logs, and events** as attributes — never metric labels (§10).

## 8. Secrets

`$std.secrets` values are **opaque handles** inside JS — the plaintext never enters the sandbox;
a script can only ever return the `"[secret:NAME]"` placeholder, never the value (see
[docs/09-sys.md](09-sys.md)). Supply them in `config.sys`. The request `config` carries no
driver credentials (they live in the services behind `http`, §5), but `config.sys.secrets` and
`config.s3` do, so terminate TLS in front of runlet and don't log request bodies.

## 9. Kubernetes specifics

- **Graceful shutdown.** runlet handles `SIGTERM`/Ctrl-C and drains in-flight requests
  (`axum::serve` with graceful shutdown). Set `terminationGracePeriodSeconds` **≥ `timeout_ms`**
  so an in-flight execution can finish before the kill.
- **Probes.** Liveness and readiness → `GET /health` (returns `200 "ok"`). It's cheap and has no
  dependencies, so it reflects "the process is up," not backend health (by design — backend
  health is per-request and surfaced as retryable capability errors).
- **Autoscaling.** Scale on CPU, or on the bulkhead headroom gauge
  `runlet_bulkhead_permits_available` (scale up as it trends toward zero). A rising
  `runlet_overload_total` rate means you're shedding — add replicas or raise the bulkhead.
- **Image.** The release image is multi-stage → distroless/static, ~26 MB. It runs fine as
  non-root with a read-only root filesystem: the script/module registries load **once at
  startup** and nothing is written at runtime. Mount `scripts_dir` / `modules_dir` read-only
  (image layer, ConfigMap, or volume).
- **Replicas are trivially consistent.** Stateless + registries-at-startup means N replicas
  behave identically; "deploy a new script/module" = roll the image/ConfigMap and restart.

## 10. Observability

Scrape `GET /metrics` (Prometheus text, no client library). The series and suggested alerts:

| Metric                                             | Alert on                                                                             |
| -------------------------------------------------- | ------------------------------------------------------------------------------------ |
| `runlet_executions_total{outcome}`                  | A rising `internal_error` / `timeout` / `capability_error` rate.                     |
| `runlet_overload_total{scope}`                      | Sustained `global` shedding (under-provisioned) or `partition` shedding (a hot key). |
| `runlet_bulkhead_permits_available` / `_total`      | Available trending toward 0 = at capacity (scale).                                   |
| `runlet_execution_duration_seconds`                 | SLO latency objectives via `histogram_quantile` (p95/p99).                           |
| `runlet_capability_op_duration_seconds{capability}` | Which downstream (`http`/`s3`) is slow, not just total.                               |

Every response also carries `meta.trace_id`, logged server-side with the raw cause — grep one
ID across the mesh for support.

**Three signals, hybrid transport.** Metrics stay **Prometheus PULL** (`/metrics`, above) — the
low-cardinality, always-scrapable pillar. Logs are **structured JSON to stdout** (the collector
tails them, so a collector outage never loses logs). Traces **PUSH via OTLP** to a collector.
Identity (tenant/user/plan) rides **traces and logs** as attributes — **never** metric labels (the
cardinality rule: identity would explode Prometheus series at multi-tenant scale).

**Enable tracing** with a `telemetry` config block:

```json
"telemetry": {
  "otlp_endpoint": "http://otel-collector:4317",
  "sample_ratio": 0.1,
  "service_name": "runlet"
}
```

- `otlp_endpoint` — OTLP/gRPC collector address. **Omit to disable tracing** (logs still emit).
  Plaintext by default (a local/in-pod collector terminates TLS to the backend, not the box) — so
  no second crypto stack is linked. Point it at a sidecar/daemonset collector.
- `sample_ratio` — fraction of **box-started** root traces to sample (`0.0`–`1.0`). A propagated
  edge `traceparent` decision is always honored; the collector does tail-sampling for errors/slow.
- Export is non-blocking (batch processor, drop-on-full) and fail-open: an unreachable collector
  never fails startup or a request. On graceful shutdown buffered spans are flushed.
- **Edge propagation (N6):** for one trace across edge → box, the nexus edge must inject
  a W3C `traceparent`; the box continues it. Until then, box-rooted traces still work. See
  `docs/design/nexus-upstream-requirements.md` (N6).

**Per-tenant usage + audit events** (billing/quota-tuning + the compliance trail). Enable with an
`events` block:

```json
"events": { "enabled": true, "buffer": 4096, "block_timeout_ms": 5, "log_buffer": 8192 }
```

- One **unified, versioned event** per request to a dedicated **stdout JSON stream** (distinct from
  the app logs — route on the envelope: `{v, event_id, ts, tenant, user, plan, trace_id, type}`):
  a `usage` event per executed request (outcome, exec time, input bytes, per-capability op counts),
  and an `audit` event per request — `allowed`, or `denied` with a reason code (anonymous /
  suspended / tenant-less / acting-scope / entitlement / quota / oversized / egress / overload).
- Identity (tenant/user/plan) rides **events**, never metric labels (cardinality). Events are
  **unsampled** (every request) — unlike traces.
- **The durable at-least-once outbox is the box's stdout, not on-box storage.** In the target
  control-plane deployment the container runtime persists the box's stdout to a node-local log file,
  and a **checkpointing collector** tails that file into the control plane's billing ingest,
  deduplicating on **`event_id`**. That file + collector *is* the durable outbox — the box stays
  stateless (no volume, no disk-full mode, no rotation on the box). **This is a deployment
  requirement:** if you enable `events` for billing/compliance, you must run a checkpointing
  stdout collector that survives box restarts, or you lose the durability guarantee.
- **Usage/audit emission is bounded block-with-timeout, not drop-on-full** (billing-grade-event-hop /
  D1). The precious usage/audit channel (`buffer`, sized generously — default `4096`) briefly waits
  up to `block_timeout_ms` (default `5`) for capacity and only drops-and-counts if the channel is
  *still* saturated when that window expires. A momentarily full channel never silently drops a
  billing/audit event; the request path is never blocked beyond the small timeout. Diagnostic `log`
  events ride a **separate** channel (`log_buffer`) that stays best-effort drop-on-full (D4), so log
  volume can never drop a usage/audit event.
- **`runlet_events_dropped_total` is an SLO / alert signal, not a routine gauge.** With
  block-with-timeout + a generous buffer it stays at zero under normal load, so **any** increment
  means a usage/audit event was actually dropped after waiting for capacity — a genuine
  revenue/compliance leak. **Alert on `increase(runlet_events_dropped_total[…]) > 0`** and treat a
  trip as an incident (raise `buffer`, shorten the writer's tail, or scale). The separate
  `runlet_log_events_dropped_total` (diagnostic logs) remains a routine best-effort gauge.
- **Graceful shutdown flushes the precious channel:** on SIGTERM the box drains buffered usage/audit
  events to stdout before exit (bounded so it can never hang), minimizing the crash-window loss.
- **Deferred: an on-box durable `DurableSink`** (redb-backed, behind the same `Sink` port, keyed on
  `event_id`) is documented as **adopt-later** (design D3), triggered when a **no-collector,
  standalone box must itself be billing-grade** (own end-to-end durability across restarts without a
  node-side log tail). It adds no dependency today — the control-plane model above already provides
  the durable outbox, and the `Sink` port + `event_id` make it a drop-in impl swap, not an
  emission-site rewrite.

## 11. Supply chain

`task supply-chain` runs cargo-audit (advisories) + cargo-deny (licenses/bans/sources) +
cargo-vet (every dependency audited or exempted). It runs as a CI gate on every PR/push
(`ci.yml`, `audit + deny + vet` job), so a new or bumped dependency that isn't vetted fails
the build. The cargo-vet version is pinned in lockstep between `task setup` and `ci.yml`
(the `imports.lock` format is version-sensitive) — bump both together. Releases are CI-only
(`.github/workflows/release.yml`, manual `workflow_dispatch`) — don't hand-edit versions.
