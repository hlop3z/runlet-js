# 16. Running and testing scripts locally

[← Back to the guide](README.md)

Two subcommands on the `runlet` binary run scripts in-process, with no server and no Docker:

- `runlet run` executes one script and prints the envelope.
- `runlet test` runs JSON test cases against registered scripts, offline and reproducibly, and
  exits non-zero on a mismatch so CI can gate on it.

Both read the same `config.json` as the server (`scripts_dir`, `modules_dir`, engine limits,
`default_currency`), so scripts run under production limits. They do not bind a port, so no
`access_token` is needed. Scripts and modules are loaded fresh on every invocation.

A complete project to copy lives in [`examples/pricing-tests`](../examples/pricing-tests).

## Commands

```
runlet [serve [--config <file>]]       start the HTTP server (default: config.json)
runlet run <script|key> [options]      run one script and print its result
    --context <file|->                 JSON context (a path, or `-` for stdin)
    --profile <full|deterministic>     engine profile (default: full)
    --allow-host <host>                allow an outbound HTTP host (repeatable)
    --sys <file>                       JSON `sys` value (secrets live here)
    --config <file>                    server config (default: config.json)
runlet test [prefix...] [options]      run script test cases
    --live                             also run `live: true` cases against the real network (other cases still use fixtures)
    --sys <file>                       JSON `sys` value (secrets live here)
    --config <file>                    server config (default: config.json)
    -v, --verbose                      print each case's full envelope (passing cases always print)
```

`run`: a target ending in `.js` or `.mjs` is read as inline source; anything else is a registry
key under `scripts_dir`. It prints the full envelope (`data`, `error`, `meta`, `effects`, `logs`)
as pretty JSON. `--allow-host` uses the real network; a manual run is not sandboxed from it.

`test`: with no arguments every test file runs. Each `prefix` selects the files whose key starts
with it (`runlet test billing` runs `billing/quote` and `billing/refund`).

Relative `scripts_dir`, `modules_dir` and `tests_dir` resolve against the current directory, so
run the commands from the project root (in CI: `cd examples/pricing-tests && runlet test`).

## Exit codes

| Code | Meaning |
|-|-|
| `0` | `run`: the script returned no error. `test`: every case passed (skipped cases do not fail). |
| `1` | `run`: the result carries an `error`. `test`: at least one case failed. |
| `2` | Usage error, bad or unreadable config, invalid test file, a test file with no matching script, unreadable `--sys` file. |

## Test files

`tests_dir` (default `tests`) holds one JSON file per script. `tests/billing/quote.json` tests the
script registered as `billing/quote`; the key is the path under `tests_dir` without `.json`. A test
file with no matching script is an error (exit 2), checked before anything runs.

```json
{
  "$schema": "../../../../container/test-file.schema.json",
  "cases": [
    {
      "name": "prices three items at the live rate",
      "context": { "sku": "A1", "qty": 3 },
      "allowed_hosts": ["rates.example.com"],
      "http": [
        {
          "request": { "method": "GET", "url": "https://rates.example.com/v1/A1" },
          "response": { "status": 200, "body": { "price": "5.00" } }
        }
      ],
      "expect": {
        "data": { "sku": "A1", "total": "15.00", "currency": "USD" },
        "effects": [{ "kind": "audit", "value": { "sku": "A1", "qty": 3, "total": "15.00" } }],
        "requests": [{ "method": "GET", "url": "https://rates.example.com/v1/A1" }]
      }
    }
  ]
}
```

Every object is closed: an unknown key anywhere is a file error. There is no `sys` or `config`
field; secrets come only from `--sys`.

### Case fields

| Field | Default | Meaning |
|-|-|-|
| `name` | required | Non-empty, unique within the file. |
| `context` | `{}` | The handler's `ctx`. |
| `profile` | `deterministic` | `deterministic` or `full`. Use `full` when the script needs the clock or entropy. |
| `allowed_hosts` | `[]` | As in the request `config`. Required (non-empty) when the case has `http` fixtures. |
| `currency` | operator `default_currency` | As `config.currency`. |
| `http` | `[]` | Fixtures, see below. |
| `live` | `false` | Real-network integration case, see below. |
| `expect` | required | At least one of `data`, `error`, `effects`, `logs`, `requests`. |
| `match` | `equal` | `equal` or `subset`; applies to `data`, `effects` and `logs`. |

Under `deterministic`, `$std.http` is available because a case's HTTP is served from fixtures,
which are a pure function of the request. The clock and entropy are removed as usual.

### Assertions

Only the keys present in `expect` are checked, with one exception: if `error` is absent, any
error returned by the script fails the case.

- `data`: compared per `match`. An explicit `"data": null` means "expect null"; it is not the
  same as omitting the key.
- `error`: always a subset match, whatever `match` says, so `{ "code": "INVALID_QTY" }` passes
  against a full error object. `"error": null` is the same as absent.
- `effects`, `logs`: arrays, per `match`. Same length is required, then each element is compared
  in order. `logs` entries are compared on `level`, `template`, `message` and `properties`;
  `seq` and `offset_us` are ignored. `"effects": null` (or `logs`/`requests`) is a file error.
- `requests`: the HTTP requests the script made, see below.
- `meta` cannot be asserted (timings are never stable).

`equal` is exact JSON equality. `subset` requires every expected object key to match
recursively and ignores extra actual keys; arrays still need the same length. In both modes
numbers compare by value (`1` equals `1.0`). Money and decimal results serialize as strings, so
they compare exactly: return `total.to_string()` and expect `"15.00"`.

## HTTP fixtures

In a test, `$std.http` keeps its normal API and result shapes; only the transport underneath is
replaced. The `allowed_hosts`, scheme and op-count checks still apply, so a test catches a script
calling a host it is not allowed to reach.

```json
{
  "request":  { "method": "POST", "url": "https://x.example.com/v1/items",
                "body": { "sku": "A1" }, "headers": { "authorization": "Bearer t" } },
  "response": { "status": 201, "body": { "id": 7 } },
  "times": 1
}
```

- `request.method` and `request.url` are required. The method is case-insensitive; the URL is
  matched exactly, including the query string the script built.
- `request.body` (optional) is JSON, compared by equality with the parsed request body. A request
  body that is not valid JSON never matches a fixture that specifies `body`. `"body": null`
  means "the request had no body"; omit `body` to match any body.
- `request.headers` (optional) is a subset match; header names are case-insensitive. The headers
  `content-type`, `content-length`, `host` and `transfer-encoding` are stripped before the
  transport sees the request, so fixture `headers` on them never match.
- `response.status` defaults to `200`. `response.body` is any JSON value: a string is sent as-is,
  anything else is JSON-encoded, so the script sees it as `res.data`. Response headers are not
  part of fixtures because scripts cannot read them.
- `times` (default `1`, minimum `1`) is how many requests the fixture must answer: exactly that
  many. Each request takes the first matching fixture that still has uses left.

Failure rules:

- A request that matches no fixture returns the in-band `{ status: 0, error }` with code
  `HTTP_NO_FIXTURE` to the script, and the case fails regardless of `expect`. Nothing ever falls
  back to the real network.
- A fixture that answered fewer than its `times` requests (including none) fails the case: it is
  stale or wrong. The report says e.g. `http[1] (GET <url>) answered 1 of 3`.

### `expect.requests`

Asserts the requests the script made, in order, with an exact count. Each entry is
subset-matched against the recorded request (`method`, `url`, optional `body` and `headers`;
header names case-insensitive; `"body": null` matches a request with no body). It applies to
non-live cases only (a `live: true` case that sets it is a file error), and `[]` asserts that no
calls were made.

## Live cases

`"live": true` marks an integration case that uses the real network and real DNS/SSRF checks.

- It runs only with `runlet test --live`; otherwise it is reported as `SKIP` and does not fail
  the run.
- It forces `profile: full` and cannot have `http` fixtures or `expect.requests`.
- The real `allowed_hosts` rules apply, so list the hosts in the case.
- Keep these out of the default CI path: they are as flaky as the network they call.

## Secrets with `--sys`

`--sys <file>` supplies the per-request `config.sys` value (the source of `$std.env` and
`$std.secrets`) to every case, or to `run`. Test files cannot carry it. Keep the file out of
version control; the conventional name is `runlet.sys.json`:

```
# .gitignore
runlet.sys.json
```

```sh
runlet test --sys runlet.sys.json
```

## Output

One line per case, then a summary:

```
PASS billing/quote › prices three items at the live rate
FAIL billing/quote › adds tax with penny-safe rounding
  data: expected {"total":"151.48"} got {"currency":"USD","sku":"B2","total":"151.47"}
SKIP billing/quote › hits the real rate API (live)
3 passed, 1 failed, 1 skipped
```

A failure lists each mismatched field as `expected ... got ...`, with a short note where useful
(unmatched request, unused fixture, count differences). `-v` additionally prints each executed
case's full envelope.

## Editor schema

`container/test-file.schema.json` is a JSON Schema (2020-12) for test files. Either set `$schema`
in the file (a relative path, as above; the loader accepts and ignores it) or map it in VS Code
`settings.json`:

```json
{
  "json.schemas": [
    {
      "fileMatch": ["**/tests/**/*.json"],
      "url": "./container/test-file.schema.json"
    }
  ]
}
```

A unit test checks that the schema's case fields match the loader's, and that the shipped example
project loads.

## CI

```yaml
- run: cargo build -p runlet
- run: cd examples/pricing-tests && ../../target/debug/runlet test
```

The step needs no network, no server and no secrets; a non-zero exit fails the job.
