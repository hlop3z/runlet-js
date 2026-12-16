## 1. Dead files and stale comments

- [x] 1.1 Delete `scripts/sweep.sh`, `scripts/loc_count.sh`, `scripts/format_markdown.sh`, `scripts/mcp_init.py` (remove `scripts/` if empty); grep the repo for any remaining reference
- [x] 1.2 Rewrite the `tokio` comment in `crates/runlet-core/Cargo.toml` to name its real users (`partition.rs` semaphores, `ssrf.rs` blocking DNS)
- [x] 1.3 Delete `examples/tauri-embed/IDEAS.md`; grep for links to it

## 2. Hasura module

- [x] 2.1 Delete `modules/hasura/client.mjs` (and `modules/` if empty) and `docs/11-hasura.md`
- [x] 2.2 Remove the Hasura entry from `docs/README.md` and renumber the list; point `docs/10-datetime.md` "Next" at `12-text.md`
- [x] 2.3 Grep for `hasura` across repo (excluding `openspec/changes/archive`) and clear any leftover reference (tests, config examples, `docs/modules.md`)

## 3. Bench crate

- [x] 3.1 Remove `crates/runlet-bench` from root `Cargo.toml` `members`, delete the directory, and drop any workspace deps only it used (`criterion`, etc.)
- [x] 3.2 Update `CLAUDE.md` ("two crates + a bench crate") and add a removal note to `docs/design/allocator-scaling.md` where it cites the `sweep` bin
- [x] 3.3 Grep for `runlet-bench` / `cargo bench` in Taskfile, CI, docs and clear references

## 4. Local traceparent parser (D1)

- [x] 4.1 Add unit tests in `crates/runlet/src/handler/telemetry.rs` for every delta-spec scenario: uppercase hex, all-zero parent id, version `ff`, `00` with extra field, wrong field lengths, future version `01` with extra field accepted (keep the existing four)
- [x] 4.2 Implement `parse_traceparent(&str) -> Option<&str>` per the spec and switch `resolve_trace_id` to it; delete `HeaderExtractor` and `PROPAGATOR`
- [x] 4.3 Remove `opentelemetry` / `opentelemetry_sdk` from `crates/runlet/Cargo.toml` and root `[workspace.dependencies]`; update the telemetry module docs and the `CLAUDE.md` observability wording

## 5. Verify

- [x] 5.1 In the Docker build container: `cargo build`, `cargo test`, `cargo clippy` (re-run until clean), `cargo fmt --all --check`
- [x] 5.2 `cargo tree -i opentelemetry` and `cargo tree -i criterion` are empty; `cargo tree -i ring` still empty
- [x] 5.3 `cargo vet prune` (pinned 0.10.2) and `cargo deny check` pass; commit the `supply-chain/` diff
