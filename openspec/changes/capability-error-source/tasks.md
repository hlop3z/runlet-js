## 1. Error taxonomy (core)

- [ ] 1.1 In `errors.rs`, replace the driver variants with `Io` + `Capability(Arc<str>)`; hand-write `Serialize` (lowercase tag / the name); derive `Clone` instead of `Copy`
- [ ] 1.2 Replace `ErrorSource::parse` with a resolver that takes the fixed set plus a "is registered" predicate (D3)
- [ ] 1.3 Update `capability_message` in `engine/classify.rs` to the D4 mapping
- [ ] 1.4 Plumb the registry (or its name set) into `read_capability_tag`; unknown source ⇒ script error

## 2. Mux owns the source

- [ ] 2.1 Drop `source` from `EgressError` / `EgressError::new`; `to_tag_json` takes the capability name
- [ ] 2.2 `capability.rs::call_backend` stamps `call.name`; `resource_not_found_json` / `ssrf_block_json` / `deny_json` use the name if registered, else `io`
- [ ] 2.3 Fix remaining `ErrorSource` call sites (`engine/types.rs`, `runlet/src/handler/gates.rs`, `log_mirror_tests.rs`) for the loss of `Copy`

## 3. Tests

- [ ] 3.1 `egress_tests.rs`: `EchoEgress` stops impersonating `db`; assert an uncaught backend error for `orders` classifies with `source == "orders"` and the generic message
- [ ] 3.2 Add: uncaught `RESOURCE_NOT_FOUND` for a registered-but-not-enabled name classifies as capability error with that name; for an unregistered name, source `io`
- [ ] 3.3 Add: a hand-thrown `__runlet` tag with an unknown source is a script error
- [ ] 3.4 Add: envelope serialization emits `"source":"kv"` for `Capability("kv")` and `"api"` for `Api`

## 4. Example, docs, consumers

- [ ] 4.1 Update `examples/kv-capability` to the new `EgressError::new(code, msg)`
- [ ] 4.2 `docs/99-errors.md`: example uses a composed name (e.g. `kv`), `source` table lists `request`/`engine`/`handler`/`api`/`io`/capability name
- [ ] 4.3 Add a breaking-change item to `crates/runlet-core/CONSUMER_NOTES.md` (EgressError signature + wire `source`)
- [ ] 4.4 Check `docs/design/composable-core.md`, `docs/03-capabilities.md`, and any metric code for source-tagging text/labels; update if present

## 5. Verify

- [ ] 5.1 `cargo clippy` (re-run until clean), `cargo test`, `cargo fmt --all --check` — in the Docker build container
- [ ] 5.2 Integration suite `python tests/test_simple.py` against the httpbin backend
