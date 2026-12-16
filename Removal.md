# Removal tracker: leftovers from the lean-down

Tracks references to features removed by the lean-down series (`drop-egress-broker`,
`drop-edge-trust`, `slim-surface`, `strip-leftovers`, `capability-error-source`) that still
describe the removed thing as current. Move rows from **Open** to **Done** as they are fixed;
delete this file when **Open** is empty.

**Not leftovers** (leave alone): removal notes ("removed on …", "formerly …"), migration guides,
`SHALL NOT exist` specs, negative tests (e.g. `POST /batch is 404`, `identity_headers_are_ignored`,
the `REMOVED_SECTIONS` boot guard), and anything under `openspec/changes/archive/`.

## Done

| Where | What was stale | Fix | Branch |
|---|---|---|---|
| `docs/09-sys.md` (+ 6 links), 2 Cargo comments | Old `$sys` name for `$std` | Renamed to `docs/09-std.md`; comments say `$std` | `chore/std-doc-rename` (merged) |
| `docs/deployment.md:83,85`, `docs/design/resilience.md`, `openspec/specs/resilience/spec.md`, comments in `config.rs`, `metrics.rs`, `gates.rs`, `handler/types.rs` | Said shed requests return `429 OVERLOADED` / `429 PARTITION_OVERLOADED`; the box returns `503` + `Retry-After` and never `429` | Changed to `503` (the old benchmark line now says "429 at the time; now 503") | `chore/leftover-cleanup` |
| `deploy/networkpolicy-pool-jsbox.yaml` header | Described trusted-header identity mode, linked deleted `docs/design/multitenant-trust.md`, named `trusted.assert_network_isolation` | Rewritten for the gateway model + top-level `assert_network_isolation` | `chore/leftover-cleanup` |
| `crates/runlet-core/CONSUMER_NOTES.md` items 1 and 5 | Resolved items labelled the old state "Today:" (item 1 lists `db`/`redis`/`s3`/`auth` drivers) | Relabelled "Was:"; item 1 points to items 7 and 9 for the driver removal | `chore/leftover-cleanup` |
| `crates/runlet/src/status.rs` test table, `openspec/specs/execution/spec.md` | `QUOTA_EXCEEDED` (box-side quota removed) and `DB_DEADLOCK` / uncaught `db` call examples (driver removed) | Rows removed; spec scenarios now say "capability call" | `chore/leftover-cleanup` |
| `crates/runlet-core/src/js/base.d.ts:84` (+ generated `container/types.d.ts`) | Log docs said entries may go to "a tenant stream" | Entries come back inline; routing is gateway policy | `chore/leftover-cleanup` |
| `crates/runlet-core/src/types.rs:8` | Interface-prefix example used removed `Db`, `Mongo` | Example is now `HttpHeaders` / `Kv…` | `chore/leftover-cleanup` |
| `crates/runlet/src/status.rs` (`non_retryable_routes_to_4xx_park`) | Test rows for `AUTH_REQUEST`, `RESOURCE_KIND_MISMATCH`, `EGRESS_PROTOCOL`, which nothing produces | Replaced with one live `409` row, `IO_ENFORCEMENT_FAILED`, so `409` stays covered (found by the local-agent audit) | `chore/leftover-cleanup` |
| `docs/99-errors.md:95` | `409` examples were removed codes | Now `IO_ENFORCEMENT_FAILED` and a capability's own non-retryable error (audit) | `chore/leftover-cleanup` |
| `crates/runlet/src/handler/response.rs:298` | "circuit breakers live in the broker" | The box runs no breaker; `Retry-After` is the configured default (audit) | `chore/leftover-cleanup` |
| `crates/runlet-core/src/capability.rs` module + `CapabilityDef` docs | Described an optional fallback egress ("e.g. a broker") | Every def binds a mandatory backend; no fallback (audit) | `chore/leftover-cleanup` |
| `crates/runlet-core/src/host.rs:12, 238-240` | "wired `Egress` (e.g. a broker)"; "driver-backed capabilities" | Composed capabilities run in the backend their def binds (audit, + one more found while fixing) | `chore/leftover-cleanup` |
| `crates/runlet-core/src/engine/types.rs:45` | Credentials "resolved operator-side from a logical resource name" | Credentials live in the backend the def binds (audit) | `chore/leftover-cleanup` |
| `[Egress]` doc links in `host.rs` (2) and `engine/types.rs` | Broken intra-doc links (already broken on `main`; only `cargo doc` with `broken_intra_doc_links` sees them) | Linked to `crate::egress::Egress` | `chore/leftover-cleanup` |
| `Cargo.toml:71, 90`, `openspec/specs/template/spec.md:14` | Cited pre-archive paths for the `datetime-value-util` / `std-template-util` ADRs | Point at `openspec/changes/archive/2026-07-10-…/design.md` (found by the second local-agent audit) | `chore/leftover-cleanup-2` |
| `CLAUDE.md` request-lifecycle section, `docs/security-hardening.md:94` | Named `handler.rs`, `engine.rs`, `runlet/src/config.rs` (now folders) and an `AppState` breaker | Folder paths (`handler/`, `engine/`, `config/guards.rs`, `engine/inject.rs`); breaker dropped (second audit) | `chore/leftover-cleanup-2` |
| `docs/design/injectable-modules.md:4`, `CONSUMER_NOTES.md:23-24, 217` | Links to deleted `pooled-capabilities.md` and nonexistent `./docs-sys/`; `db.rs` described as current | Link to `composable-core.md`; `db.rs` note marked past; `docs-sys` dropped (second audit) | `chore/leftover-cleanup-2` |
| `crates/runlet-core/src/egress.rs:40`, `openspec/specs/execution/spec.md:283` | `DB_TIMEOUT` example; "driver-backed capability" and "`http`/`auth`" | `KV_TIMEOUT`; "composed capability", "`http`" (second audit) | `chore/leftover-cleanup-2` |
| `max_ops` docs (`config.rs:64, 121`, `README.md:571`) | "HTTP/DB operations (default 50)", "instruction count", "HTTP + DB" | Default `1500`; caps `http` calls, `$std.io.call` calls and `emit` effects, each counted separately (third local-agent audit) | `chore/leftover-cleanup-3` |
| `README.md:583`, `docs/99-errors.md:99, 104` | "quota" as a 503 cause; `Retry-After` from a circuit-breaker cool-down | Quota dropped; `Retry-After` is the configured `retry_after_seconds` (third audit) | `chore/leftover-cleanup-3` |
| `README.md:611`, `docs/security-hardening.md:13` | "Stop databases"; "no authN … relies entirely on a gateway" | "Stop the test backend (httpbin)"; describes the `access_token` bearer + exposed-bind refusal (third audit) | `chore/leftover-cleanup-3` |
| `openspec/config.yaml:5`, `base.d.ts:2` (+ `types.d.ts`), `container/{README.md,tsconfig.json}`, `docs/` (guide, use cases, design docs), code comments, test temp-dir names, `tests/test_simple.py` docstrings, `CLAUDE.md` | Old product name `jsbox` in text nobody types or selects | Renamed to `runlet`; "extracted from jsbox" in `lib.rs` kept as history | `chore/leftover-cleanup-4` |
| `crates/runlet-core/CONSUMER_NOTES.md` items 3, 4, 6 | Open items said "Today:" without a recheck | 3 and 6 still accurate; 4 marked moot (`LogicHost::new` takes no `Handle` since `drop-egress-broker`) | `chore/leftover-cleanup-4` |
| `docs/design/diagnostic-logging.md:113` | "nexus owns" the playground UI | "the gateway owns it" | `chore/leftover-cleanup-4` |
| `deploy/networkpolicy-pool-jsbox.yaml` ingress selectors | `part-of: nexus` / `component: edge` named one specific gateway deployment | Generic `gateway` example labels with a replace-me comment | `chore/leftover-cleanup-4` |

## Open

| Where | What is stale | Notes |
|---|---|---|
| `container/docker-compose.yml` service + container name `jsbox`; `deploy/networkpolicy-pool-jsbox.yaml` file name, policy name `pool-jsbox-edge-only`, pod label `pool: jsbox`; the `JSBOX_URL` env var in `tests/test_simple.py` | Old product name, in names operators type or select | Deferred: renaming breaks existing deployments and scripts, so do it as its own change with a migration note. |

**Won't fix:** `engine.rs` / `handler.rs` named as files in design docs, `docs/security-hardening.md` and a few comments. They were split into `engine/` / `handler/` but the references still name the right module, and the security-hardening list is a dated record.
