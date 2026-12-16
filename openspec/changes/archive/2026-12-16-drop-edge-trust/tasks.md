## 1. Single request pipeline in `/execute` (D1, D5)

- [x] 1.1 `handler/mod.rs`: remove trusted-identity resolution, span identity attribution, member authz, quota, principal-kind admission and audit/usage emission; `resolve_partition` drops its identity argument (header → body field → `None` default); `cache_ns = partition`
- [x] 1.2 `handler/gates.rs`: delete `resolve_identity`, `enforce_member_authz`, `enforce_quota`, the principal-kind gate and `requested_capabilities` if now unused; keep `enforce_auth` (`ct_eq`), `header_partition`, `resolve_script`, `admit`
- [x] 1.3 `handler/types.rs`: remove `TrustedRuntime`, identity/quota/contract/event fields from `AppState` and `ExecuteBlocking`; keep partition/bulkhead/breaker/metrics
- [x] 1.4 `handler/telemetry.rs`: stop recording tenant/user/plan; optionally record the resolved partition (D7)

## 2. Logs channel and `log_level` (D3, D4)

- [x] 2.1 `handler/types.rs`: add optional `log_level` to the `/execute` request body; reject an unknown level name with `MALFORMED_REQUEST` (400) before execution
- [x] 2.2 `handler/mod.rs`: pass the body `log_level` to `Invocation::log_level` (replacing the trusted header source)
- [x] 2.3 `handler/response.rs`: serialize `Outcome.logs` as `logs` whenever non-empty, on both success and error paths; remove the capture gating and its doc comments
- [x] 2.4 Replace `handler/log_mirror_tests.rs` with tests for: logs present when logged, partial trail on error, field omitted when nothing logged, per-request override lowers the floor, invalid level → 400

## 3. `/batch` gates (D6)

- [x] 3.1 `handler/batch_items.rs` and `handler/lifecycle.rs`: remove per-item / per-phase authz, quota and `emit_denied`/`emit_executed` hooks; keep resolve → size validate → admit → execute
- [x] 3.2 `handler/batch.rs`: remove batch-level identity resolution; keep batch-level `enforce_auth`
- [x] 3.3 `handler/batch_tests.rs`, `handler/partition_tests.rs`: delete trusted/quota/authz cases; keep fairness, size-limit, ordering, lifecycle-barrier cases

## 4. Delete the trust and events modules

- [x] 4.1 Delete `crates/runlet/src/{identity,contract,authz,quota,events}.rs` and their `mod` lines and wiring in `main.rs` (event pipeline startup, contract verifier, `TrustedRuntime`)
- [x] 4.2 Delete `handler/trusted_pipeline_tests.rs`
- [x] 4.3 Remove `runlet_events_dropped_total` and `runlet_log_events_dropped_total` from the metrics exposition, plus any reject counters only fed by the removed gates
- [x] 4.4 `status.rs`: remove status mappings for the deleted error codes (`ANONYMOUS_FORBIDDEN`, `SUSPENDED_*`, `TENANT_REQUIRED`, `ACTING_SCOPE_REQUIRED`, `CONTRACT_MISSING`, `ENTITLEMENT_REQUIRED`, `PRINCIPAL_KIND_FORBIDDEN`, `QUOTA_EXCEEDED`)
- [x] 4.5 `crates/runlet/Cargo.toml`: drop `reqwest` and `jsonwebtoken`; drop them from `[workspace.dependencies]` if nothing else uses them

## 5. Config (D2)

- [x] 5.1 `config/mod.rs`: remove `TrustedConfig`, `ContractConfig`, `TrustedHeaders`, `QuotaConfig`, `EventsConfig` and their defaults
- [x] 5.2 `config/guards.rs`: remove `check_trusted_isolation`, `check_principal_kind_admission`, `check_contract_config`; keep `check_exposure` and `check_ssrf_relaxation` (rewording any trusted-edge text)
- [x] 5.3 Add the removed-key load check: refuse to start when the raw config has a top-level `trusted` or `events` key, naming the key and that the gateway now owns it
- [x] 5.4 `config/tests.rs`: delete trusted/contract/events tests; add tests that a config with `trusted` or `events` fails to load and that a clean config still loads

## 6. Core doc comments

- [x] 6.1 `runlet-core/src/host.rs` (`Invocation::log_level`, `Outcome.logs`): reword "trusted gateway / capture run" comments to the per-request override; no code change

## 7. Integration harness

- [x] 7.1 `tests/test_simple.py`: delete `_start_trusted_box`, `test_trusted_acting_scope`, `_start_contract_box`, `_contract_boot_rejects_incomplete`, `test_contract_verification`, `_start_events_box`, `_read_events`, `test_per_tenant_events` and their `main()` calls
- [x] 7.2 Add a harness case: `/execute` with a logging handler returns `logs`; with `log_level: "debug"` returns the debug entry
- [x] 7.3 Add a harness case: a config containing `trusted` makes the box refuse to start

## 8. Docs

- [x] 8.1 Delete `docs/design/multitenant-trust.md` and `docs/design/nexus-upstream-requirements.md`; remove links to them (`docs/README.md`, `README.md`, `docs/deployment.md`, Cargo.toml comments)
- [x] 8.2 `docs/design/diagnostic-logging.md`: rewrite routing as "returned in the response; the gateway routes"
- [x] 8.3 `docs/02-api.md` and `README.md`: document `logs` and `log_level`; remove trusted headers and `x-identity-contract`
- [x] 8.4 `docs/deployment.md` and `docs/security-hardening.md`: state the gateway contract (bearer token, network placement, sets `X-Partition-Key` per tenant, owns identity/authz/quota/billing/log routing)
- [x] 8.5 `CLAUDE.md`: remove trusted-identity mode, per-tenant events and the log stream; describe the single pipeline and the ungated `logs` field

## 9. Verify

- [x] 9.1 `cargo fmt --all --check`
- [x] 9.2 `cargo clippy` (re-run until clean) and `cargo test`
- [x] 9.3 `python tests/test_simple.py` passes
- [x] 9.4 `cargo tree -i ring` is still empty; `cargo deny check` and `cargo vet` pass (prune or adjust exemptions after dropping `reqwest`/`jsonwebtoken`)
- [x] 9.5 `grep -rn "trusted\|identity\|quota\|audit" crates/runlet/src` leaves no references to the removed mode
