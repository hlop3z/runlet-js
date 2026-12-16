## 1. Error taxonomy (core)

- [x] 1.1 In `errors.rs`, replace the driver variants with `Io` + `Capability(Arc<str>)`; hand-write `Serialize` (lowercase tag / the name); derive `Clone` instead of `Copy`
- [x] 1.2 Replace `ErrorSource::parse` with a resolver that takes the fixed set plus a "is registered" predicate (D3)
- [x] 1.3 Update `capability_message` in `engine/classify.rs` to the D4 mapping
- [x] 1.4 Plumb the registry (or its name set) into `read_capability_tag`; unknown source ⇒ script error

## 2. Mux owns the source

- [x] 2.1 Drop `source` from `EgressError` / `EgressError::new`; `to_tag_json` takes the capability name
- [x] 2.2 `capability.rs::call_backend` stamps `call.name`; `resource_not_found_json` / `ssrf_block_json` / `deny_json` use the name if registered, else `io`
- [x] 2.3 Fix remaining `ErrorSource` call sites (`engine/types.rs`, `runlet/src/handler/gates.rs`, `log_mirror_tests.rs`) for the loss of `Copy`

## 3. Tests

- [x] 3.1 `egress_tests.rs`: `EchoEgress` stops impersonating `db`; assert an uncaught backend error for `orders` classifies with `source == "orders"` and the generic message
- [x] 3.2 Add: uncaught `RESOURCE_NOT_FOUND` for a registered-but-not-enabled name classifies as capability error with that name; for an unregistered name, source `io`
- [x] 3.3 Add: a hand-thrown `__runlet` tag with an unknown source is a script error
- [x] 3.4 Add: envelope serialization emits `"source":"kv"` for `Capability("kv")` and `"api"` for `Api`

## 4. Example, docs, consumers

- [x] 4.1 Update `examples/kv-capability` to the new `EgressError::new(code, msg)`
- [x] 4.2 `docs/99-errors.md`: example uses a composed name (e.g. `kv`), `source` table lists `request`/`engine`/`handler`/`api`/`io`/capability name
- [x] 4.3 ~~Add a breaking-change item to `CONSUMER_NOTES.md`~~ — skipped: no consumers, no backward compatibility needed (user decision)
- [x] 4.4 Check `docs/design/composable-core.md`, `docs/03-capabilities.md`, and any metric code for source-tagging text/labels; update if present

## 5. Verify

- [x] 5.1 `cargo clippy` (re-run until clean), `cargo test`, `cargo fmt --all --check` — in the Docker build container
- [x] 5.2 ~~Integration suite~~ — skipped: the stock server registers no `CapabilityDef` and the suite asserts no `source`, so it cannot reach this change; its harness needs native `cargo run` (WDAC-blocked here). Covered by the egress unit tests.
