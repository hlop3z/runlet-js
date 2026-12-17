# `runlet run` / `runlet test` Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add in-process `runlet run` and `runlet test` subcommands to the `runlet` binary, with `$std.http` served by an injectable transport so tests run offline against fixtures.

**Architecture:** `runlet-core` gains a generic `HttpTransport` seam (real `reqwest` transport by default, selectable per `Invocation`). The `runlet` binary gets a sync `main` that dispatches to serve / run / test; the test-file format, the fixture transport, assertions and reporting all live in `runlet`. Both commands build the host through the same config path as the server.

**Tech Stack:** Rust 2024 (1.92), rquickjs 0.12, reqwest (blocking), serde_json, axum/tokio (serve only).

**Spec:** `docs/superpowers/specs/2026-12-16-cli-run-test-design.md`

## Global Constraints

- Dependency direction: `runlet` → `runlet-core` only. No test-format code in `runlet-core`.
- No new crates (no `clap`, no JSON-schema validator crate). `cargo vet` / `cargo deny` must stay green.
- `$std.http` script-facing API and in-band result shapes unchanged in every mode.
- No silent network fallback: unmatched request ⇒ in-band `HTTP_NO_FIXTURE` + case fails.
- Test files never carry `sys`; secrets come only from `--sys <file>`.
- Exit codes: `0` pass/success, `1` test failure / `run` returned an error, `2` usage, config or test-file error.
- Defaults: case `profile` = `deterministic`, `match` = `equal`, fixture `status` = 200, fixture `times` = 1, config `tests_dir` = `tests`.
- Build/test only inside the Docker build container (WDAC blocks native cargo): `docker exec runlet_build sh -c 'cd /work && cargo …'`.
- Gates after the last edit of each task: `cargo fmt --all --check`, `cargo clippy --workspace` (plain, not `--all-targets`), `cargo test --workspace`, and `cargo test -p runlet-core --no-default-features`.
- Lib/bin code obeys the workspace restriction lints (no indexing/slicing, no single-char idents, `#[expect(..., reason = …)]` over `allow`). Test code is exempt.
- Module split: a module that has a submodule is a `mod.rs` directory; no wildcard imports.

## Review Focus

1. **Windows path separators** — `tests_dir\billing\invoice.json` must map to key `billing/invoice` (pinned in Task 5).
2. **Query strings built by `$std.http.get(url, params)`** — a fixture URL `https://h/x?a=1&b=two` must match what the wrapper builds from `{a: 1, b: "two"}` (pinned in Task 8).
3. **Fixtures with empty `allowed_hosts`** — `$std.http` would not exist and the script would fail with a confusing `TypeError`; the loader must reject it with a clear message (pinned in Task 5).
4. **Engine errors in tests** — `expect.error: {"code": "TIMEOUT"}` / a syntax error must be matchable as the system envelope, not only handler-returned errors (pinned in Task 7 and Task 8).
5. **Request body key order** — fixture `body: {"a":1,"b":2}` must match a script sending `{b:2, a:1}` (pinned in Task 6).

---

### Task 1: Extract the HTTP transport seam in `runlet-core` (behaviour-preserving)

**Files:**
- Move: `crates/runlet-core/src/http.rs` → `crates/runlet-core/src/http/mod.rs` (keeps `mod tests;`)
- Create: `crates/runlet-core/src/http/transport.rs`
- Test: `crates/runlet-core/src/http/transport_tests.rs`

**Interfaces:**
- Produces (all `pub`, re-exported from `runlet_core::http`, gated like today on `feature = "http"`):
  ```rust
  pub struct HttpRequest<'a> { pub method: &'a str, pub url: &'a str, pub body: &'a str,
                               pub headers: &'a BTreeMap<String, String> }
  pub struct HttpResponse { pub status: u16, pub body: String }
  pub struct HttpError { pub fault: Fault, pub message: String }   // existing type, made pub
  impl HttpError { pub const fn new(fault: Fault, message: String) -> Self }
  pub trait HttpTransport: Send + Sync {
      fn send(&self, req: &HttpRequest<'_>) -> Result<HttpResponse, HttpError>;
      fn is_deterministic(&self) -> bool { false }
  }
  pub(crate) struct ReqwestTransport { /* client, allowed hosts, allow_private */ }
  impl ReqwestTransport {
      pub(crate) fn new(allowed_hosts: &[String], allow_private: bool, wildcard_allowed: bool)
          -> Result<Self, Box<dyn Error + Send + Sync>>;
  }
  pub fn inject_http(qctx: &Ctx<'_>, allowed_hosts: &[String], max_ops: usize,
                     allow_private: bool, wildcard_allowed: bool,
                     transport: Arc<dyn HttpTransport>)
      -> Result<Collector<HttpMetric>, Box<dyn Error + Send + Sync>>;
  ```

- [ ] **Step 1: Write the failing test** `stub_transport_serves_in_band_response` in `transport_tests.rs`: create a `rquickjs` runtime + context, define `$std = {}` the way the existing http tests/engine do, call `inject_http(..., &["api.example.com".into()], 10, false, false, Arc::new(Stub))` where `Stub::send` returns `HttpResponse { status: 201, body: "{\"ok\":true}".into() }`; eval `JSON.stringify($std.http.get("https://api.example.com/x"))`; assert it equals `{"status":201,"data":{"ok":true}}`. Second test `unlisted_host_never_reaches_transport`: stub flips an `AtomicBool`; GET `https://other.example/x`; assert flag false and result `status` is `0` with `error.code == "HTTP_SSRF_BLOCKED"`.

- [ ] **Step 2: Run to verify it fails**
Run: `cargo test -p runlet-core http::transport_tests`
Expected: compile error — `inject_http` takes 5 arguments / `HttpTransport` not found.

- [ ] **Step 3: Implement.** Move `execute_http` + client construction (redirect policy, `SsrfResolver`, timeout, body cap) into `ReqwestTransport::send`. Split `validate_url` so the core keeps parse + scheme + `allowed_hosts` and returns `(host, port)`, and **`block_private_ip` moves into `ReqwestTransport::send`** (it resolves DNS). The `__http` closure: op limit → validate → `transport.send` → metric (`response_bytes = body.len()`) → format `{"status":N,"body":<json-escaped body>}` exactly as today. `inject_apis` builds `Arc::new(ReqwestTransport::new(...)?)` and passes it.

- [ ] **Step 4: Run to verify pass + no regression**
Run: `cargo test -p runlet-core` → all pass (existing `http/tests.rs` SSRF tests unchanged, adjusted only for the split `validate_url` signature).

- [ ] **Step 5: Gates + commit**
```bash
git add crates/runlet-core/src/http
git commit -m "refactor(core): extract HttpTransport seam from the http capability"
```

---

### Task 2: Select the transport per `Invocation`; fixture transports allowed under `Deterministic`

**Files:**
- Modify: `crates/runlet-core/src/host.rs` (`Invocation`, its `Debug`, `with_defaults`, `run`)
- Modify: `crates/runlet-core/src/engine/types.rs` (`ExecParams`)
- Modify: `crates/runlet-core/src/engine/inject.rs` (`inject_apis`)
- Modify: `crates/runlet-core/src/lib.rs` (re-export `HttpTransport, HttpRequest, HttpResponse, HttpError`)
- Test: `crates/runlet-core/src/engine/transport_tests.rs` (registered in `engine/mod.rs` like the other `*_tests.rs`)

**Interfaces:**
- Consumes: Task 1 `HttpTransport`, `inject_http(..., transport)`.
- Produces:
  ```rust
  // Invocation (feature = "http")
  pub http_transport: Option<Arc<dyn HttpTransport>>,
  pub fn http_transport(mut self, transport: Arc<dyn HttpTransport>) -> Self;   // not const
  // ExecParams (feature = "http")
  pub(crate) http_transport: Option<&'a Arc<dyn HttpTransport>>,
  ```
- Rule in `inject_apis`: inject `http` when `allowed_hosts` is non-empty **and** (`profile == Full` **or** the supplied transport `is_deterministic()`). `None` transport ⇒ `ReqwestTransport` (Full only). Clock/entropy pruning untouched.

- [ ] **Step 1: Write failing tests** in `transport_tests.rs`, building `ExecParams` the way `egress_tests.rs` does:
  - `deterministic_with_fixture_transport_gets_http` — deterministic stub, `Profile::Deterministic`, hosts `["api.example.com"]`; handler returns `$std.http.get("https://api.example.com/x").data`; outcome data equals the stub body.
  - `deterministic_with_nondeterministic_transport_has_no_http` — same with `is_deterministic() == false`; handler returns `typeof $std.http`; data is `"undefined"`.
  - `deterministic_still_prunes_clock` — deterministic stub; handler returns `typeof $std.datetime.now`; `"undefined"`.
  - `full_profile_uses_supplied_transport` — `Profile::Full`, non-deterministic stub; data equals stub body.
  - `transport_error_is_in_band` — stub returns `Err(HttpError::new(Fault::new("HTTP_NO_FIXTURE", false, ErrorOwner::Developer), "no fixture".into()))`; handler returns the raw result; `status == 0`, `error.code == "HTTP_NO_FIXTURE"`.

- [ ] **Step 2: Run to verify failure**
Run: `cargo test -p runlet-core engine::transport_tests` → compile error (no `http_transport` field).

- [ ] **Step 3: Implement** the fields, setter, plumbing from `Invocation` into `ExecParams` in `LogicHost::run`, and the injection rule. `Invocation`'s `Debug` prints `http_transport` as `.is_some()`.

- [ ] **Step 4: Run** `cargo test -p runlet-core` and `cargo test -p runlet-core --no-default-features` → pass.

- [ ] **Step 5: Gates + commit** `feat(core): per-invocation HttpTransport; fixture transports allowed under Deterministic`

---

### Task 3: Sync `main`, argument parsing, shared host boot

**Files:**
- Modify: `crates/runlet/src/main.rs` (becomes: parse args → dispatch; `#[global_allocator]` stays)
- Create: `crates/runlet/src/boot.rs` — config → registries → pool → `LogicHost`
- Create: `crates/runlet/src/serve.rs` — today's async server body, unchanged behaviour
- Create: `crates/runlet/src/cli/mod.rs` — `Command`, `parse_args`, usage text
- Test: `crates/runlet/src/cli/parse_tests.rs`

**Interfaces:**
- Produces:
  ```rust
  pub(crate) enum Command {
      Serve { config: PathBuf },
      Run(RunArgs),
      Test(TestArgs),
      Help,
  }
  pub(crate) struct RunArgs { pub target: String, pub context: Option<String> /* path or "-" */,
      pub profile: Profile, pub allow_hosts: Vec<String>, pub sys: Option<PathBuf>, pub config: PathBuf }
  pub(crate) struct TestArgs { pub prefixes: Vec<String>, pub live: bool, pub sys: Option<PathBuf>,
      pub config: PathBuf, pub verbose: bool }
  pub(crate) struct UsageError(pub String);
  pub(crate) fn parse_args(args: &[String]) -> Result<Command, UsageError>;   // args excludes argv[0]
  pub(crate) struct Booted { pub host: LogicHost, pub registry: Arc<ScriptRegistry>,
      pub engine_cfg: EngineConfig, pub config: Config }
  pub(crate) fn boot(config_path: &Path) -> Result<Booted, Box<dyn Error + Send + Sync>>;
  ```
- `main` is a plain `fn main() -> ExitCode`. It installs the `aws_lc_rs` provider once, then: `Serve` builds a multi-thread tokio runtime and blocks on `serve::run(booted)`; `Run`/`Test` run **without** a tokio runtime (the real transport uses `reqwest::blocking`, which panics inside an async context). `serve` calls `config.check_exposure()` and initialises telemetry; `run`/`test` do neither (they bind nothing).

- [ ] **Step 1: Write failing tests** (`parse_tests.rs`), one assertion each:
  - `[]` ⇒ `Serve { config: "config.json" }`
  - `["--help"]` and `["help"]` ⇒ `Help`
  - `["run", "a.js"]` ⇒ `Run` with `profile: Full`, `context: None`, empty hosts
  - `["run", "billing/invoice", "--context", "-", "--profile", "deterministic", "--allow-host", "a", "--allow-host", "b"]` ⇒ fields set, `allow_hosts == ["a","b"]`
  - `["test", "billing", "acme/x", "--live", "-v", "--sys", "s.json", "--config", "c.json"]` ⇒ `TestArgs` set
  - `["run"]` (missing target), `["run", "a.js", "--profile", "fast"]`, `["test", "--bogus"]`, `["deploy"]` ⇒ `Err(UsageError)`

- [ ] **Step 2: Run** `cargo test -p runlet cli::parse_tests` → fails (module missing).

- [ ] **Step 3: Implement** parser (hand-written loop over `args`), `boot`, `serve`, new `main`. On `UsageError` print it plus usage to stderr, exit `2`.

- [ ] **Step 4: Verify** `cargo test --workspace` passes; then the live suite still passes:
Run: `docker compose up -d --wait httpbin && cargo build -p runlet && python tests/test_simple.py`
Expected: same pass count as on `main`.

- [ ] **Step 5: Gates + commit** `refactor(runlet): sync main with serve/run/test dispatch and shared boot`

---

### Task 4: `runlet run`

**Files:**
- Create: `crates/runlet/src/cli/envelope.rs`
- Create: `crates/runlet/src/cli/run.rs`
- Test: `crates/runlet/src/cli/envelope_tests.rs`, `crates/runlet/src/cli/run_tests.rs`

**Interfaces:**
- Consumes: Task 3 `RunArgs`, `boot`.
- Produces:
  ```rust
  /// {data, error, effects, logs, meta: {exec_time_us, io}} as a serde_json::Value.
  /// Engine errors become `err.into_envelope(config.error_debug, config.timeout_retryable)`.
  pub(crate) fn outcome_json(outcome: Outcome, exec_time_us: u128, error_debug: bool,
                             timeout_retryable: bool) -> Value;
  pub(crate) fn outcome_failed(envelope: &Value) -> bool;     // error is non-null
  pub(crate) fn load_sys(path: &Path) -> Result<SysConfig, Box<dyn Error + Send + Sync>>;
  pub(crate) fn run_command(args: &RunArgs, out: &mut dyn Write) -> Result<ExitCode, Box<dyn Error + Send + Sync>>;
  ```
- `effects` and `logs` are always present in this JSON (empty arrays), unlike the HTTP response which omits them. A malformed handler envelope becomes `EngineError::Malformed` as in `handler/response.rs::success_response`.
- Target rule: ends with `.js` or `.mjs` ⇒ read file, `Invocation::inline`; else `Invocation::registered`. `--context -` reads stdin; no `--context` ⇒ `{}`. Context must be a JSON object (exit 2 otherwise).

- [ ] **Step 1: Write failing tests**
  - `envelope_tests`: success `{"data":1,"error":null}` ⇒ `data == 1`, `error == null`, `effects == []`; handler error ⇒ `outcome_failed == true`; `ExecOutcome::Error(EngineError::Syntax(..))` ⇒ `error.code == "SYNTAX_ERROR"` (use the code the classifier actually emits — read `engine/classify.rs`); logs entry keeps `level`, `message`.
  - `run_tests` (temp dir + config file with `scripts_dir`): inline `handler(ctx){return json({n: ctx.n*2}, null)}` with context file `{"n":2}` ⇒ exit 0 and stdout JSON `data == {"n":4}`; key-mode against `scripts_dir` ⇒ exit 0; handler returning an error ⇒ exit 1; unknown key ⇒ exit 1 with `error.code == "SCRIPT_NOT_FOUND"`; context `[1]` ⇒ exit 2.

- [ ] **Step 2: Run** `cargo test -p runlet cli::` → fails.
- [ ] **Step 3: Implement**; `main` dispatch prints pretty JSON to stdout.
- [ ] **Step 4: Run** `cargo test -p runlet` → pass.
- [ ] **Step 5: Gates + commit** `feat(runlet): runlet run executes one script in-process`

---

### Task 5: Test-file format, loader and discovery

**Files:**
- Modify: `crates/runlet/src/config/mod.rs` — `pub(crate) tests_dir: PathBuf` (serde default `"tests"`; `Default` impl too)
- Create: `crates/runlet/src/testing/mod.rs`, `crates/runlet/src/testing/file.rs`
- Test: `crates/runlet/src/testing/file_tests.rs`

**Interfaces:**
- Produces:
  ```rust
  #[serde(deny_unknown_fields)] pub(crate) struct TestFile { pub cases: Vec<Case> }
  #[serde(deny_unknown_fields)] pub(crate) struct Case {
      pub name: String, #[serde(default)] pub context: Map<String, Value>,
      #[serde(default = "deterministic")] pub profile: CaseProfile,   // Deterministic | Full
      #[serde(default)] pub allowed_hosts: Vec<String>,
      pub currency: Option<String>,
      #[serde(default)] pub http: Vec<Fixture>,
      #[serde(default)] pub live: bool,
      pub expect: Expect,
      #[serde(default)] pub r#match: MatchMode,                     // Equal (default) | Subset
  }
  #[serde(deny_unknown_fields)] pub(crate) struct Expect {
      pub data: Option<Value>, pub error: Option<Value>, pub effects: Option<Vec<Value>>,
      pub logs: Option<Vec<Value>>, pub requests: Option<Vec<Value>> }
  #[serde(deny_unknown_fields)] pub(crate) struct Fixture { pub request: FixtureRequest,
      pub response: FixtureResponse, #[serde(default = "one")] pub times: u32 }
  #[serde(deny_unknown_fields)] pub(crate) struct FixtureRequest { pub method: String, pub url: String,
      pub body: Option<Value>, pub headers: Option<BTreeMap<String, String>> }
  #[serde(deny_unknown_fields)] pub(crate) struct FixtureResponse {
      #[serde(default = "two_hundred")] pub status: u16, #[serde(default)] pub body: Value }
  pub(crate) struct LoadedFile { pub key: String, pub path: PathBuf, pub cases: Vec<Case> }
  pub(crate) struct FileError { pub path: PathBuf, pub message: String }
  pub(crate) fn discover(tests_dir: &Path, prefixes: &[String]) -> Result<Vec<LoadedFile>, FileError>;
  pub(crate) fn key_for(tests_dir: &Path, file: &Path) -> String;  // '/'-joined, no extension
  pub(crate) const CASE_FIELDS: &[&str];   // used by the schema drift test (Task 9)
  ```
- `$schema` top-level key is allowed (editors). Files sorted by key for stable output.
- Validation (each a `FileError`, exit 2): invalid JSON / unknown field (incl. `sys`, `config`); empty `name` or duplicate name in a file; `http` non-empty with empty `allowed_hosts` ("fixtures need allowed_hosts to enable $std.http"); `live: true` with non-empty `http`; `live: true` with explicit `profile: deterministic` is overridden to `Full` (not an error); `expect` with no keys; fixture `times == 0`.
- Prefix filter: a file is kept when its key starts with any prefix (no prefixes ⇒ all).

- [ ] **Step 1: Write failing tests** — one per validation rule above, plus `key_for(Path::new("t"), Path::new("t\\billing\\invoice.json")) == "billing/invoice"` and the same with `/`; defaults (`profile == Deterministic`, `match == Equal`, `status == 200`, `times == 1`); `"sys": {}` in a case ⇒ error mentioning `sys`; prefix filter keeps `billing/invoice` for `billing` and drops `acme/x`.
- [ ] **Step 2: Run** `cargo test -p runlet testing::file_tests` → fails.
- [ ] **Step 3: Implement** with `std::fs` recursive walk (`*.json` only).
- [ ] **Step 4: Run** → pass.
- [ ] **Step 5: Gates + commit** `feat(runlet): test-file format and discovery`

---

### Task 6: Fixture transport

**Files:**
- Create: `crates/runlet/src/testing/fixtures.rs`
- Test: `crates/runlet/src/testing/fixtures_tests.rs`

**Interfaces:**
- Consumes: Task 1 `HttpTransport`, `HttpRequest`, `HttpResponse`, `HttpError`; Task 5 `Fixture`.
- Produces:
  ```rust
  pub(crate) struct RecordedRequest { pub method: String, pub url: String,
      pub body: Option<Value>, pub headers: BTreeMap<String, String> }
  pub(crate) struct FixtureTransport { /* Mutex<state> */ }
  impl FixtureTransport {
      pub(crate) fn new(fixtures: Vec<Fixture>) -> Self;
      pub(crate) fn finish(&self) -> FixtureReport;
  }
  pub(crate) struct FixtureReport { pub requests: Vec<RecordedRequest>,
      pub unmatched: Vec<RecordedRequest>, pub unused: Vec<usize> /* fixture indexes */ }
  pub(crate) const HTTP_NO_FIXTURE: Fault = Fault::new("HTTP_NO_FIXTURE", false, ErrorOwner::Developer);
  ```
- Matching: method case-insensitive, URL exact; fixture `body` (if set) equals the request body parsed as JSON (empty request body ⇒ `None`, never matches a set body); fixture `headers` (if set) are a subset, names case-insensitive. First fixture with uses left wins. Response `body`: `Value::String(s)` ⇒ `s`; any other value ⇒ `serde_json::to_string`. `is_deterministic() == true`. Every request (matched or not) is recorded.

- [ ] **Step 1: Write failing tests**: `matches_method_and_url`; `body_matches_regardless_of_key_order` (fixture `{"a":1,"b":2}` vs request body `{"b":2,"a":1}`); `header_subset_case_insensitive`; `times_two_serves_twice_then_no_fixture`; `first_unused_match_wins`; `no_match_returns_http_no_fixture_and_is_recorded_unmatched`; `unused_fixture_reported`; `string_body_sent_verbatim_object_body_json_encoded`.
- [ ] **Step 2: Run** → fails. **Step 3: Implement.** **Step 4: Run** → pass.
- [ ] **Step 5: Gates + commit** `feat(runlet): fixture-backed HttpTransport for tests`

---

### Task 7: Assertions

**Files:**
- Create: `crates/runlet/src/testing/assert.rs`
- Test: `crates/runlet/src/testing/assert_tests.rs`

**Interfaces:**
- Consumes: Task 4 `outcome_json` output shape; Task 5 `Expect`, `MatchMode`; Task 6 `FixtureReport`.
- Produces:
  ```rust
  pub(crate) struct Mismatch { pub field: String /* "data", "error", "effects[1]", "requests", "http" */,
      pub expected: Value, pub actual: Value, pub note: Option<String> }
  pub(crate) fn json_matches(expected: &Value, actual: &Value, mode: MatchMode) -> bool;
  pub(crate) fn check_case(expect: &Expect, mode: MatchMode, envelope: &Value,
                           http: Option<&FixtureReport>) -> Vec<Mismatch>;   // empty = pass
  ```
- Rules (spec §5): `subset` on objects = every expected key matches recursively; on arrays = same length, element-wise subset; scalars by JSON equality (numbers by value). `error` is **always** subset. `expect.error` absent + non-null error ⇒ mismatch; present + null error ⇒ mismatch. `logs` entries: drop `seq` and `offset_us` from actual before comparing. `requests`: exact count, in order, each element subset against `{method, url, body, headers}`. HTTP: any `unmatched` ⇒ mismatch `field: "http"` naming the request; any `unused` ⇒ mismatch naming the fixture index.

- [ ] **Step 1: Write failing tests**: equal vs subset on nested objects; subset array length mismatch fails; `error` subset passes `{"code":"OUT_OF_STOCK"}` against a larger error even under `match: equal`; system envelope `{"code":"TIMEOUT", ...}` matched by `{"code":"TIMEOUT"}`; missing `expect.error` with error ⇒ one mismatch on `error`; `expect.error` with null ⇒ mismatch; logs ignore `seq`/`offset_us`; requests order matters; unmatched and unused produce `http` mismatches.
- [ ] **Step 2–4:** run → fail; implement; run → pass.
- [ ] **Step 5: Gates + commit** `feat(runlet): test assertions`

---

### Task 8: `runlet test` runner and report

**Files:**
- Create: `crates/runlet/src/testing/runner.rs`, `crates/runlet/src/testing/report.rs`
- Modify: `crates/runlet/src/main.rs` (dispatch `Test`)
- Test: `crates/runlet/src/testing/runner_tests.rs`

**Interfaces:**
- Consumes: Tasks 3–7.
- Produces:
  ```rust
  pub(crate) enum CaseStatus { Pass, Fail(Vec<Mismatch>), Skipped /* live without --live */ }
  pub(crate) struct CaseResult { pub key: String, pub name: String, pub status: CaseStatus, pub envelope: Value }
  pub(crate) fn run_case(booted: &Booted, key: &str, case: &Case, sys: Option<&SysConfig>, live: bool) -> CaseResult;
  pub(crate) fn test_command(args: &TestArgs, out: &mut dyn Write) -> Result<ExitCode, Box<dyn Error + Send + Sync>>;
  pub(crate) fn render(results: &[CaseResult], verbose: bool, out: &mut dyn Write) -> io::Result<()>;
  ```
- `run_case`: `Invocation::registered(key, ctx)` with case profile, `caps.allowed_hosts`, `sys`, `default_currency` (case `currency` else `config.default_currency`); non-live ⇒ `.http_transport(Arc::new(FixtureTransport::new(case.http)))` (always set, even with no fixtures, so nothing reaches the network); live ⇒ no transport (real). Envelope from `outcome_json`. Then `check_case`.
- A test file whose key has no registered script ⇒ exit 2 (`FileError`-style message) before running anything.
- Output: `PASS key › name`, `FAIL key › name` + per mismatch `  <field>: expected <compact json> got <compact json>`, `SKIP key › name (live)`; final line `N passed, M failed, K skipped`. `-v` adds the pretty envelope under each case. Exit 1 if any `Fail`, else 0.

- [ ] **Step 1: Write failing tests** (temp project: config with `scripts_dir`, `tests_dir`):
  - pricing script calling `$std.http.get("https://rates.example.com/v1/" + ctx.sku, {cur: "USD", n: 2})` with a fixture URL `https://rates.example.com/v1/A1?cur=USD&n=2` ⇒ `Pass` (Review Focus 2).
  - same script, no fixture ⇒ `Fail` with an `http` mismatch, and nothing hit the network.
  - `while(true){}` script with `expect.error: {"code":"TIMEOUT"}` and a low `timeout_ms` in the temp config ⇒ `Pass` (Review Focus 4).
  - `live: true` case without `--live` ⇒ `Skipped`; summary counts it.
  - test file for a missing script ⇒ `test_command` returns exit 2.
  - `test_command` over one failing + one passing case ⇒ exit 1 and output contains `1 passed, 1 failed, 0 skipped`.
  - `$std.datetime.now` is undefined in a default (deterministic) case; defined with `profile: "full"`.
- [ ] **Step 2–4:** run → fail; implement; run → pass.
- [ ] **Step 5: Gates + commit** `feat(runlet): runlet test runner`

---

### Task 9: Schema, example project, docs, CI

**Files:**
- Create: `container/test-file.schema.json` (JSON Schema 2020-12 for Task 5's format; `additionalProperties: false` everywhere; no `sys`)
- Create: `examples/pricing-tests/` — `config.json` (`scripts_dir: "scripts"`, `tests_dir: "tests"`), `scripts/billing/quote.js` (uses `$`/money and one `$std.http.get` for a rate, `emit("audit", …)`), `tests/billing/quote.json` (≥3 cases: happy path with fixture + `expect.requests`, a handler error matched by `code`, a `match: subset` case)
- Create: `docs/16-testing.md` (technical tone): commands, file format, fixtures, live cases, `--sys`, exit codes, editor schema mapping
- Modify: `README.md` (short "Run and test scripts locally" section linking `docs/16-testing.md`), `PROJECT.md` (Architecture: CLI subcommands + `HttpTransport` seam; Capabilities: test-file contract), `config.example.json` (`tests_dir`)
- Modify: `.github/workflows/` integration workflow: step `cd examples/pricing-tests && ../../target/debug/runlet test`
- Test: `crates/runlet/src/testing/schema_tests.rs`

**Interfaces:**
- Consumes: Task 5 `CASE_FIELDS`, `discover`.

- [ ] **Step 1: Write failing tests**: `schema_case_fields_match_loader` — parse the schema (`include_str!("../../../../container/test-file.schema.json")`), collect `$defs.case.properties` keys, assert sorted equal to sorted `CASE_FIELDS`; `example_project_loads` — `discover("examples/pricing-tests/tests", &[])` succeeds (path from `CARGO_MANIFEST_DIR`).
- [ ] **Step 2: Run** → fail. **Step 3:** write schema, example, docs, CI step. **Step 4:** `cargo test --workspace` passes, and `cd examples/pricing-tests && cargo run -p runlet -- test` prints all PASS, exit 0.
- [ ] **Step 5: Gates + commit** `docs: runlet test schema, example project, and testing guide`
