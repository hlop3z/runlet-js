## 1. Fold runlet-wire's kept parts into runlet-core (D3)

- [x] 1.1 Move `Egress`/`EgressError` into `runlet-core/src/egress.rs` (replacing the re-export); drop wire-only serde derives if nothing else needs them
- [x] 1.2 Move `ErrorOwner`/`Fault`/`DynamicFault`/`dynamic_fault_json`/`__runlet` envelope into `runlet-core/src/errors.rs`
- [x] 1.3 Move `Collector` + `new_collector`/`record`/`drain`/`check_op_limit` into `runlet-core/src/sandbox.rs`; delete unused `op_count`
- [x] 1.4 Delete `runlet-core/src/breaker.rs` re-export and any `CircuitBreaker` references
- [x] 1.5 Update `runlet-core/src/lib.rs` re-exports so `CapabilityDef` embedders get `Egress`/`EgressError` from `runlet_core`
- [x] 1.6 `cargo build -p runlet-core` and `-p runlet-core --no-default-features` compile with no `runlet_wire` import in core

## 2. Remove fallback egress from the core mux (D2)

- [x] 2.1 Remove `Invocation::egress`, `ExecParams.egress`, `MuxCall.fallback`, builder `fallback_egress`, and `CapabilityRegistry`'s fallback field
- [x] 2.2 In `CapabilityRegistry::dispatch_inner`, route registered names to their own backend only; an unregistered/unenabled name returns the classified `RESOURCE_NOT_FOUND` error before any backend
- [x] 2.3 Reject a `CapabilityDef` with no backend at host construction (config error); update the `CapabilityDef::new` doc comment
- [x] 2.4 Make `inject_registry` skip mux injection when no def is enabled (no `$std.io` in the stock server); drop the `params.egress.is_none()` condition
- [x] 2.5 Remove `EGRESS_UNAVAILABLE` / `egress_unavailable_json` from core
- [x] 2.6 Rewrite `engine/egress_tests.rs`: keep def routing, SSRF for `ScriptControlled`, op-limit, fail-closed-on-panic, classified backend errors; add "no backend ⇒ build error" and "unknown name ⇒ `RESOURCE_NOT_FOUND`"; drop fallback / raw-io / deterministic-no-io-broker cases that no longer apply
- [x] 2.7 Delete core's `check_local_egress_url` (`http.rs`, `lib.rs` export)

## 3. Strip broker and box-direct egress from the runlet server

- [x] 3.1 Delete `crates/runlet/src/broker.rs` and `crates/runlet/src/local_io.rs`; remove their `mod` lines and `BrokerTransport`/`local_resources`/`local_client` wiring in `main.rs`
- [x] 3.2 `config/mod.rs`: remove `broker_socket`, `broker_quic`/`BrokerQuic`, `local_resources`/`LocalResource` and their defaults/comments; `config/guards.rs`: remove `check_local_resources`; `config/tests.rs`: delete the local-resource tests
- [x] 3.3 `handler/types.rs`: remove broker/local fields from app state, `RequestConfig.io`/`RequestIo`, `broker_names`, and the `WireInit` builder
- [x] 3.4 `handler/mod.rs`: remove session setup, identity forwarding (tenant/actor/`principal_kind`/`on_behalf_of`), `BoxEgress` composition and `.egress(...)`, and the related `ExecuteBlocking` fields
- [x] 3.5 `handler/lifecycle.rs` and `handler/batch_items.rs`: remove the same session-open, `EGRESS_UNAVAILABLE` and forwarding blocks
- [x] 3.6 `handler/response.rs`: remove `BackendMetrics`/`LocalIoMetric`/`EgressMetrics`, `session_error_envelope`, and the driver-kind `meta.io` keys (keep `http`/`s3`)
- [x] 3.7 `handler/telemetry.rs` and `events.rs`: remove driver-kind `io_count`/usage counters and the `BackendMetrics` drain; `status.rs`: remove the `EGRESS_UNAVAILABLE → 503` mapping
- [x] 3.8 Remove `runlet_db_breaker_trips_total` from the metrics exposition and its telemetry feed
- [x] 3.9 `handler/gates.rs`: switch the edge bearer-token compare to a local `ct_eq` on `subtle::ConstantTimeEq` (keep constant-time semantics + its unit test); drop io names from `requested_capabilities`
- [x] 3.10 Delete `handler/request_io_tests.rs` and `fail_closed_envelope_tests.rs`; drop `local_client`/`local_resources` from `batch_tests.rs`, `execute_status_tests.rs`, `trusted_pipeline_tests.rs`

## 4. Delete the runlet-wire crate and its dependencies

- [x] 4.1 Remove `crates/runlet-wire` from the workspace members and from every crate's `[dependencies]`; delete the directory
- [x] 4.2 Remove `quinn`, `rcgen` from workspace deps; move `subtle` to `crates/runlet`; drop runlet's `hex`; drop tokio `io-util` if now unused
- [x] 4.3 Rewrite the stale wire/`io.call`/broker comments in `runlet-core/Cargo.toml` and `runlet/Cargo.toml`
- [x] 4.4 Verify `cargo tree -i quinn` is empty and `cargo tree -i ring` is still empty

## 5. Examples, bench, container, harness

- [x] 5.1 Delete `examples/go-quic-broker/` and `examples/python-fastapi-box-direct/`; update `examples/README.md`
- [x] 5.2 Update `examples/kv-capability` and `runlet-bench/benches/mux.rs` to the new import paths (and current `$std.io` surface); confirm `cargo run -p kv-capability` still round-trips
- [x] 5.3 `container/docker-compose.yml`, `container/run.sh`, `container/README.md`: remove the `fabricd` service and broker wiring
- [x] 5.4 `tests/test_simple.py`: delete the box-direct section and its call in `main()`; fix the stale broker comments
- [x] 5.5 Delete or rewrite `tests/stress_test.py` and `tests/stress_breaker_esm.py` to drop `broker_socket`/`io` (delete the breaker one; keep plain stress if it still has value without io)
- [x] 5.6 `.github/workflows/integration.yml`: drop the wire-contract comment

## 6. Types, docs, specs, project notes

- [x] 6.1 `runlet-core/src/js/base.d.ts`: update the `Io` doc text (no `config.io`, in-process only); regenerate `container/types.d.ts` so `types_dts_is_up_to_date` passes
- [x] 6.2 Delete `docs/design/resource-egress.md` and `docs/design/network-fabric.md`; fix links to them
- [x] 6.3 Update `docs/design/{composable-core,multitenant-trust,pooled-capabilities,resilience,allocator-scaling}.md` and `docs/{01-getting-started,02-api,03-capabilities,99-errors,deployment,modules,README,security-hardening,use-cases}.md` to the two-path model; add the `local_resources → http.allowed_hosts` migration note in `deployment.md`
- [x] 6.4 Update root `README.md`, `CLAUDE.md` (two-repo section, workspace crate list, capability model, fabricd references), `crates/runlet-core/CONSUMER_NOTES.md` (`runlet_wire` → `runlet_core` paths, no `fallback_egress`), `openspec/guidelines.md`
- [x] 6.5 Update the stale `fabric-out-of-scope` memory note (fabricd is now dropped, not just in another repo)

## 7. Verify

- [x] 7.1 `cargo fmt --all --check`
- [x] 7.2 `cargo clippy` (the project gate), re-running until clean
- [x] 7.3 `cargo test` (workspace) including `types_dts_is_up_to_date`
- [x] 7.4 Integration: `task test-backends-up` then `python tests/test_simple.py`
- [x] 7.5 `cargo vet prune` + `cargo vet` (0.10.2), `cargo deny check`, `cargo audit`; commit `supply-chain/` changes
- [x] 7.6 `grep -rn "runlet_wire\|broker_socket\|broker_quic\|local_resources\|EGRESS_UNAVAILABLE\|fabricd\|WireInit"` over code, docs and specs (excluding `openspec/changes/archive`) returns nothing unexpected
