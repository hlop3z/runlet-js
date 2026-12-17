# `runlet run` / `runlet test` — design

Date: 2026-12-16 · Status: draft for approval

## Intent

Script authors are runlet's real users, and today their only loop is "start the server, `curl` it".
Give them two commands on the existing binary:

- `runlet run` — execute one script locally and print the envelope.
- `runlet test` — run JSON test cases against scripts, offline and reproducibly, and fail CI on a
  mismatch.

The test runner is what makes runlet's two differentiators usable: the `Deterministic` profile
(byte-identical, audit-grade runs) and exact `$`/`Decimal` money math become golden tests for
pricing/billing rules.

runlet-js owns the test-file format. `runlet-admin` (which had a Python runner and an earlier format)
is being dropped; we borrow its layout and `equal`/`subset` matching, nothing must stay compatible.

## Goals

- `runlet run` and `runlet test` as subcommands of the existing `runlet` binary; bare `runlet`
  still serves exactly as today.
- In-process execution through `LogicHost::run` — no server, no Docker — using the same
  `config.json` (limits, `scripts_dir`, `modules_dir`) as production, so tests run under production
  limits.
- Tests are offline and deterministic by default: `$std.http` is served by a **mock transport** fed
  from fixtures in the test case.
- A test can assert `data`, `error`, `effects`, `logs`, and the HTTP requests the script made.
- A committed JSON Schema for test files, beside `container/types.d.ts`.
- Exit code gates CI.

## Non-goals

- Running against a remote/running server (approach C below).
- Watch mode, coverage, parallel test execution, a JSON/JUnit report format (possible later).
- Asserting on `meta` (timings are never stable).
- Exposing HTTP response headers to scripts (see "Fixtures" — scripts can't read them today).
- Hot-reloading the server's registry. The CLI loads scripts/modules fresh on each invocation, so
  the old "restart after editing a module" problem doesn't exist here.

## Anti-goals

- **No test-only semantics in `$std.http`.** The script-facing API and its in-band
  `{status, data}` / `{status: 0, error}` results are identical in every mode.
- **No silent fallback to the network.** A request without a matching fixture fails the case
  explicitly; it never reaches a real host.
- **No secrets in committed test files.**
- **No new heavy dependency** for argument parsing (no `clap`); keep the supply-chain surface
  (`cargo vet`/`deny`) as it is.

## Constraints

- Dependency direction stays inward: `runlet` → `runlet-core`. The test-file format and the fixture
  transport live in `runlet`; `runlet-core` gains only a generic transport seam.
- `Profile::Deterministic` currently removes `http` entirely (`engine/inject.rs`, `inject_apis`).
- The SSRF private-IP check (`ssrf::block_private_ip`) resolves DNS, so it cannot run in an offline
  test.
- Project rules: snake_case script-facing names, `cargo fmt --all --check` and plain
  `cargo clippy` gates, Docker build workflow on this machine (WDAC).

## Approaches

| | Approach | Trade-off | |
|-|-|-|-|
| **A** | Subcommands on the existing `runlet` binary, in-process via `LogicHost` | One artifact and one config loader, so tests use production limits; `docker run … runlet test` works in CI. Costs a small hand-written arg parser in `main.rs`. | **Chosen** |
| B | Separate `runlet-cli` binary linking `runlet-core` | Server binary untouched, but two artifacts, and the config loader (in `runlet`) would be moved or duplicated — a duplicate can drift and test under the wrong limits. | Rejected |
| C | HTTP client against a running server (runlet-admin's model) | Tests exactly the deployed box, but brings back "start a server first", the thing being removed. | Rejected |

For HTTP in tests, two options were weighed: **fixtures served by an injectable transport** (chosen)
vs. real network only (rejected: flaky, unusable in deterministic CI). Real network remains an
explicit opt-in for integration tests.

## Design

### 1. HTTP transport seam (`runlet-core`)

Split today's `http.rs` at its natural seam, `execute_http(&client, method, url, body, headers)`:

```rust
pub struct HttpRequest<'a> { pub method: &'a str, pub url: &'a str,
                             pub body: &'a str, pub headers: &'a BTreeMap<String, String> }
pub struct HttpResponse   { pub status: u16, pub body: String }

pub trait HttpTransport: Send + Sync {
    fn send(&self, req: &HttpRequest<'_>) -> Result<HttpResponse, HttpError>;
    /// True when responses are a pure function of the request (fixtures). Gates `http`
    /// under `Profile::Deterministic`.
    fn is_deterministic(&self) -> bool { false }
}
```

- **Stays in core, above the transport, for every transport:** op-count limit, URL parse,
  scheme allowlist, `allowed_hosts` check, metrics into `meta.io.http`, in-band error shaping. So a
  test still catches a script calling a host it isn't allowed to.
- **Moves into the real transport:** the `reqwest` client, the private-IP/DNS check, the
  DNS-pinning resolver, redirect validation, timeout, body-size cap. Behaviour of the real path is
  unchanged.
- `Invocation` gains a builder setter `http_transport(Arc<dyn HttpTransport>)`; `None` = the real
  transport, exactly as today. The HTTP server never sets it.
- **Profile rule:** under `Deterministic`, `http` is injected only when the supplied transport
  reports `is_deterministic()`. Clock/entropy removal is unchanged. Under `Full`, any transport.
- `HttpError`/`Fault` become public enough for an out-of-crate transport to return an in-band
  error with a code (needed for `HTTP_NO_FIXTURE`).

### 2. CLI surface (`runlet` binary)

```
runlet                                   # serve (unchanged)
runlet run  <file.js | key> [--context <file.json | ->] [--profile full|deterministic]
            [--allow-host <h>]... [--sys <file.json>] [--config <config.json>]
runlet test [<key-prefix>...] [--live] [--sys <file.json>] [--config <config.json>] [-v]
```

- Hand-written parsing; unknown flag or bad usage → message + exit 2.
- `--config` defaults to `./config.json` like the server.
- `run`: a path ending in `.js`/`.mjs` is read as inline source; otherwise it's a registry key.
  Profile defaults to `full`; `--allow-host` fills `allowed_hosts` (real network — it's a manual run).
  Prints the full envelope (`data`, `error`, `meta`, `effects`, `logs`) as pretty JSON to stdout.
  Exit 0 when `error` is null, 1 otherwise.
- `test`: see below. Exit 0 all pass, 1 any failure, 2 usage/config/test-file error.
- `--sys <file>`: JSON for `$std.env`/`$std.secrets` (the per-request `config.sys` shape). Kept
  outside test files; the recommended default name `runlet.sys.json` goes in `.gitignore` docs.

### 3. Test files

- New config key `tests_dir` (default `tests`). `tests_dir/<key>.json` tests the script with key
  `<key>`. A test file without a matching script is an error (exit 2).
- `runlet test billing` runs every file whose key starts with `billing`.

```json
{
  "$schema": "../container/test-file.schema.json",
  "cases": [
    {
      "name": "prices three items with live rate",
      "context": { "qty": 3, "sku": "A1" },
      "profile": "deterministic",
      "allowed_hosts": ["rates.example.com"],
      "http": [
        { "request":  { "method": "GET", "url": "https://rates.example.com/v1/A1" },
          "response": { "status": 200, "body": { "price": "5.00" } } }
      ],
      "expect": {
        "data": { "total": "15.00" },
        "effects": [{ "kind": "audit", "value": { "sku": "A1" } }],
        "requests": [{ "method": "GET", "url": "https://rates.example.com/v1/A1" }]
      },
      "match": "equal"
    }
  ]
}
```

Case fields:

| Field | Default | Meaning |
|-|-|-|
| `name` | required | Unique within the file. |
| `context` | `{}` | The handler's `ctx`. |
| `profile` | `deterministic` | `full` if the case needs clock/entropy. |
| `allowed_hosts` | `[]` | As in the request `config`. Non-empty enables `$std.http`. |
| `currency` | operator default | As `config.currency`. |
| `http` | `[]` | Fixtures (below). |
| `live` | `false` | Integration case: real transport, skipped unless `--live`. Forces `profile: full`; `http` fixtures not allowed. |
| `expect` | required | Any of `data`, `error`, `effects`, `logs`, `requests`. Only keys present are checked. |
| `match` | `equal` | `equal` or `subset`; applies to `data`, `effects`, `logs`. |

No `sys` field — rejected by the schema and the loader.

### 4. Fixtures and the mock transport (`runlet` binary)

- `request`: `method` and `url` required, matched exactly (URL including the query string the
  script built). Optional `body` (JSON, compared by equality after parsing the request body) and
  `headers` (subset, header names case-insensitive).
- `response`: `status` (default 200), `body` (JSON value; a string is sent as-is, anything else is
  JSON-encoded so the script sees it as `res.data`).
- Optional `times` (default 1): how many requests this fixture may answer.
- Each request takes the **first** fixture that matches and still has uses left.
- **No match:** the transport returns an in-band error `HTTP_NO_FIXTURE` (so the script sees an
  ordinary `{status: 0, error}`), and the case **fails** regardless of `expect`, reporting the
  unmatched request.
- **Unused fixture** (uses left at the end): the case fails — a fixture nobody called is a stale or
  wrong test.
- The transport records every request; `expect.requests` asserts them **in order, with exact
  count**, each entry subset-matched (`method`, `url`, optional `body`, `headers`).
- Response headers are not part of fixtures: `$std.http` does not expose response headers to
  scripts today. If it ever does, fixtures gain `response.headers`.

### 5. Assertions

- `error`: always subset (pass `{ "code": "OUT_OF_STOCK" }`). If `expect.error` is absent, any
  error fails the case; if present, a null error fails it.
- `data`, `effects`, `logs`: per `match`. `subset` on arrays means same length, each element
  subset-matched (order matters). `logs` entries are compared on `level`, `template`, `message`
  and `properties` only; `seq` and `offset_us` (timing) are ignored.
- Value equality is JSON equality; numbers compare by value. Money/decimal results are strings in
  JSON, so they compare exactly.

### 6. Output

One line per case: `PASS billing/invoice › prices three items` / `FAIL …`, then for a failure a
compact expected-vs-actual diff of the failing field, then a summary `N passed, M failed, K skipped`.
`-v` prints the full envelope for each case.

### 7. Schema and docs

- `container/test-file.schema.json` (JSON Schema 2020-12), hand-written. A unit test loads every
  example test file shipped in the repo, validates it with the Rust loader, and checks the schema's
  field list matches the loader's, so the two can't drift.
- New doc page in `docs/` (testing scripts) and a README section; `PROJECT.md` gets the CLI and the
  transport seam under Architecture.
- `container/tsconfig.json` / VS Code mapping example for `tests/**/*.json` → schema.

## Calls made in writing this up (flagged for review)

1. Under `Deterministic`, `http` is allowed when the transport is fixture-backed. Without this,
   the default test profile could never exercise HTTP scripts.
2. A fixture left unused fails the case (strict). A per-fixture `times` covers repeated calls.
3. A request with no fixture fails the case even if the script handled the in-band error.
4. Live cases are marked per case (`live: true`) and only run with `--live`.
5. The private-IP/DNS check moves into the real transport, since a mock has no network to guard.
   The `allowed_hosts` and scheme checks still apply to every transport.
6. Response headers are left out of fixtures because scripts can't read them today.

## Left to the builder

- Plumbing `Invocation.http_transport` → `ExecParams` → `inject_apis`/`inject_http`.

- Module layout inside `runlet` (e.g. `cli/`, `testing/`) following the module-split conventions.
- Exact diff rendering.
- Whether `HttpResponse` carries response bytes for metrics or the core recomputes them.
- Example scripts + test files to ship (a money/pricing example with an `http` fixture is wanted).
