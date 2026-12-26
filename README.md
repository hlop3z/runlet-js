# runlet

A sandboxed JavaScript execution engine built in Rust. Send a JS handler function + context via HTTP, get structured `{data, error, meta}` back.

Powered by QuickJS (via rquickjs), axum, and mimalloc.

> 🧒 **New here?** Start with the friendly, beginner-first guide in **[`docs/`](docs/README.md)** —
> it explains `http` and how to handle money/decimals in plain language.

## [Docker](https://github.com/dufeut/runlet-js/pkgs/container/runlet-js)

- [Docker-Compose](container/)

```sh
docker run --rm -it -p 4172:3000 ghcr.io/dufeut/runlet-js:latest
```

```sh
curl -X POST http://localhost:4172/execute -H "Content-Type: application/json" \
-d '{
  "script": "function handler(ctx) { return json({ greeting: \"hello \" + ctx.name }, null); }",
  "context": { "name": "Alice" }
}'
```

## Quick start

```sh
cargo run
# Server starts on http://127.0.0.1:3000
```

## Endpoint

```
POST /execute
```

### Request

```json
{
  "script": "function handler(ctx) { return json({ greeting: 'hello ' + ctx.name }, null); }",
  "context": { "name": "Alice" },
  "config": {
    "allowed_hosts": ["api.example.com"]
  }
}
```

The box ships **one in-engine built-in** — `http` (script-controlled URL, SSRF-guarded).
Any other service (a database, cache, queue, mail relay, object storage, …) is reached over `$std.http`
to a co-located service you run and allowlist by `host:port` — the box holds no driver and no
credential. Embedding `runlet-core` as a library, you can instead compile your own capability into
your binary — see [Build your own capability](docs/03-capabilities.md), with a runnable fork-me
example at [`examples/kv-capability`](examples/kv-capability/src/main.rs)
(`cargo run -p kv-capability`).

| Field                  | Required | Description                                                              |
| ---------------------- | -------- | ------------------------------------------------------------------------ |
| `script`               | one of   | JS source defining a `handler(ctx)` function                             |
| `key`                  | one of   | Registered-script key (see [Registered scripts](#registered-scripts))    |
| `context`              | no       | JSON object passed as `ctx` to the handler                               |
| `config.allowed_hosts` | no       | Hosts the script can reach via `$std.http.*` (`["*"]` = any, `[]` = disabled). A `host:port` entry (e.g. `localhost:8000`) lifts the private-IP block for that exact target only — the production-safe way to reach a co-located service |
| `config.sys`           | no       | `$std.env` / `$std.secrets` context                                      |

### Response

```json
{
  "data": { "greeting": "hello Alice" },
  "error": null,
  "meta": {
    "trace_id": "be04701d-2480-45ec-acb9-787a1be024ba",
    "script_bytes": 82,
    "context_bytes": 16,
    "total_input_bytes": 98,
    "exec_time_us": 950,
    "io": {
      "http": [{ "method": "GET", "host": "api.example.com", "status": 200, "duration_us": 410 }]
    }
  }
}
```

Always `{data, error, meta}`. The handler controls `data` and `error` via the `json()`
bridge. `meta.io` carries one entry per capability the request actually used — currently `http`
— each an array of that capability's per-operation metrics;
capabilities that made no calls are omitted (so `io` is `{}` for a pure-compute run). On a **system-generated** failure, `error` is a structured envelope —
`{ type, source, code, message, retryable, owner, details?, debug? }` — that a client can
branch on without parsing strings; `meta.trace_id` correlates it with server logs. See
[`docs/99-errors.md`](docs/99-errors.md) for the full contract.

A handler that calls [`emit(kind, value)`](#emitkind-value--tagged-effects) also gets a
top-level `effects` array (`[{ kind, value }]`); it is omitted when nothing was emitted. A handler
that logs via [`log.*`](#log--diagnostic-logging) gets a top-level `logs` array, likewise omitted
when nothing was logged. An optional request field `"log_level"` (`trace`…`error`) lowers or raises
the log floor for that one request; an unknown level is a `400 MALFORMED_REQUEST`.

### Registered scripts

Instead of sending source on every call, deploy scripts as files and execute them by
key. Point `scripts_dir` (in `config.json`) at a directory; every `*.js` file under it
is loaded **once at startup**, keyed by its relative path without the extension
(`acme/billing/pricing.js` → `acme/billing/pricing`):

```json
{ "key": "acme/billing/pricing", "context": { "qty": 3, "price": 5 } }
```

A request must carry **exactly one** of `script` / `key` (400 `SCRIPT_XOR_KEY`
otherwise); an unknown key is a 404 `SCRIPT_NOT_FOUND`. Both modes execute through the
identical engine path — same sandbox, same fresh context per request, and `config`
stays per-request either way. Key-mode responses echo the key back in `meta.key`. The
registry is read-only at runtime: changing scripts means redeploying files (image
layer, ConfigMap, mounted volume) and restarting — so N replicas stay trivially
consistent. Design notes: [`docs/design/script-registry.md`](docs/design/script-registry.md).

### ES modules (`import` / `export`)

A handler may be authored as a native **ES module** — `export` its handler and `import`
shared helper modules:

```js
import { quote, withTax } from "acme/pricing";

export default function handler(ctx) {
  return json(withTax(quote(ctx.items, ctx.unit)), null);
}
```

Both `export default function handler` and `export function handler` (named) are accepted.
The mode is auto-detected: a source with a top-level `export` runs as a module, anything
else runs as a classic script (`function handler(ctx) { … }` keeps working unchanged).

**Importable modules** are operator-authored libraries under `modules_dir` (in
`config.json`): every `*.js` / `*.mjs` file is loaded **once at startup**, with a specifier
that is its relative path without the extension (`acme/pricing.mjs` → `acme/pricing`). A
handler `import`s by that specifier. Resolution is a pure in-memory lookup with **no
filesystem access** — a script can `import` only registered modules; an unknown or
traversal specifier (`../`, `/etc/…`) never resolves. Modules run in the same sandbox as
the handler (same memory/timeout/`max_ops` budget) and are read-only at runtime, like the
script registry. Author them with any bundler (`esbuild --bundle --format=esm`) and drop
the output in. Authoring how-to: [`docs/modules.md`](docs/modules.md); design notes:
[`docs/design/injectable-modules.md`](docs/design/injectable-modules.md).

### Operational endpoints

Besides `POST /execute`, the server exposes two
unauthenticated read-only endpoints for liveness and scraping:

```
GET /health    -> 200 "ok"
GET /metrics   -> 200 Prometheus text (version 0.0.4)
```

`/metrics` is dependency-free (no client library) and reports per-outcome execution
counters plus live resilience signals — so a dashboard or alert can watch shed load and a
flapping database without parsing logs:

| Metric                                 | Type      | Labels                                                                                                                       | Meaning                                                                         |
| -------------------------------------- | --------- | ---------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| `runlet_executions_total`               | counter   | `outcome` (`success`, `script_error`, `capability_error`, `timeout`, `memory_limit`, `malformed_response`, `internal_error`) | Executions by terminal outcome.                                                 |
| `runlet_rejections_total`               | counter   | —                                                                                                                            | Requests rejected before execution (bad body, routing, oversized).              |
| `runlet_overload_total`                 | counter   | `scope` (`global`, `partition`)                                                                                              | Requests shed by the bulkhead (Tier 1) / partition cap (Tier 5).                |
| `runlet_bulkhead_permits_available`     | gauge     | —                                                                                                                            | Free global bulkhead permits right now.                                         |
| `runlet_bulkhead_permits_total`         | gauge     | —                                                                                                                            | Configured global bulkhead capacity.                                            |
| `runlet_execution_duration_seconds`     | histogram | `le`                                                                                                                         | Execution wall-clock latency (`_bucket`/`_sum`/`_count`; executions that ran).  |
| `runlet_capability_op_duration_seconds` | histogram | `capability` (`http`), `le`                                                                                | Per-capability op latency — which downstream is slow, not just total exec time. |

## JS API

### json(data, error)

The return contract. Every handler must return via `json()`:

```js
function handler(ctx) {
  if (!ctx.name) {
    return json(null, { message: "name is required" });
  }
  return json({ greeting: "hello " + ctx.name }, null);
}
```

### emit(kind, value) — tagged effects

Always available (no config). While `return json(...)` carries *the answer*, `emit(kind, value)`
proposes **structured side outputs** — an audit trail, a stream of findings, or an intent for a
trusted host to perform. They come back on the response as an ordered top-level
`effects: [{ kind, value }]` list — **even if the handler later throws**, so a partial run keeps
everything it emitted ("logic proposes, the host disposes").

```js
function handler(ctx) {
  emit("decided", { tier: "tier-3", reason: "spend > 10k" }); // an audit/decision trail
  for (const m of ctx.mismatches) emit("finding", m);         // itemized findings, kept on a throw
  return json({ ok: true }, null);
}
// → { "data": { "ok": true }, "error": null, "meta": {...},
//     "effects": [ { "kind": "decided", "value": {...} }, { "kind": "finding", "value": {...} }, ... ] }
```

- `kind` is a **required** non-empty string routing tag (≤ 64 chars); `value` is any JSON value,
  passed through verbatim and opaque to the platform.
- A missing, empty, non-string, or over-long `kind` throws and records nothing; the per-execution
  emit count is bounded by `max_ops`.
- A run that never emits carries no `effects` key. See
  [`docs/design/effects-channel.md`](docs/design/effects-channel.md) for the design rationale.

### log.* — diagnostic logging

Always available (no config). The sandbox has **no `console`**; `log.*` is the structured,
leveled diagnostic channel — **diagnostics, not billing; lossy by design.** Each call takes a
Serilog-style message template plus named properties; the entry keeps the template, the properties,
and the rendered message.

```js
function handler(ctx) {
  log.info("charged {user} {amount}", { user: ctx.id, amount: "10.00" }); // → "charged 42 10.00"
  const l = log.with({ requestId: ctx.reqId }); // bound context on every entry from `l`
  if (retry) l.warn("retrying attempt {n}", { n });
  return json({ ok: true }, null);
}
```

- Levels `trace` < `debug` < `info` < `warn` < `error`; a call below the configured floor
  (default `info`) is discarded cheaply — no allocation, no capture.
- `log.with(fields)` derives a logger with bound context merged into every entry (a per-call key
  overrides a bound one).
- **Lossy + bounded:** capped at 256 entries / 256 KB per entry / 1 MB total per execution; an
  oversize entry is truncated. Entries logged before a handler throws are still captured.
- **Returned, not routed.** Captured entries come back on the `/execute` response as a top-level
  `logs` list (on success and failure). The script cannot pick a sink; where logs go next — a
  playground, a log store, nowhere — is the gateway's decision.

**`log` vs `emit`:** `emit` is what the run *did* (platform-facing, always-on, part of the
reproducible outputs — decisions/intent); `log` is how it *went* (developer-facing,
level-filtered, lossy, outside the reproducible contract). See
[`docs/design/diagnostic-logging.md`](docs/design/diagnostic-logging.md) for the rationale.

### $ / money — currency-safe money · Decimal — exact numbers

Both always available (no config), backed by the same `rust_decimal` engine that reads
`NUMERIC` columns, so in-script math matches the database exactly. JavaScript has no
operator overloading, so use **methods**, not `+ - * /`. Method names are snake_case.

**`$` / `$std.money`** is a currency-bound value: precision follows the currency's ISO 4217 minor
unit, arithmetic never mixes currencies (no implicit FX), and splitting is penny-safe. The
currency resolves through a cascade — explicit arg → per-request `config.currency` → operator
`default_currency`:

```js
function handler(ctx) {
  var gross = $("100.00", "USD").add_pct(8.25).round(); // 108.25 USD
  // arithmetic: add sub (same currency) · mul(n) · div(n)→money / div(money)→Decimal ratio · neg abs
  // percent:    pct add_pct sub_pct     rounding: round(mode?)  ["half_up" default, "half_even", up/down/ceil/floor]
  // split:      allocate(weights) allocate_to(n) split(n)   (largest-remainder, sums exactly)
  // compare:    cmp eq lt lte gt gte is_zero is_negative is_positive
  // convert:    convert(to, rate, mode?)  (you supply the rate: 1 this = rate `to`; no FX data ships)
  // out:        to_minor() (integer cents) · amount()→Decimal (exact) · currency()
  //             format() → "USD 108.25" · to_string() → "108.25" (rounded half-up, padded to the minor unit)
  return json({ total: gross, cents: gross.to_minor() }, null);
  // json → { "total": { "amount": "108.25", "currency": "USD", "minor_units": 10825 }, "cents": 10825 }
}
```

Localized display (`$108.25`, `108,25 $`) is your frontend's job: the sandbox has no `Intl`, so feed
the JSON `amount` string and `currency` to `Intl.NumberFormat` — see
[docs/05-decimal.md](docs/05-decimal.md#showing-money-to-people-frontend).

#### Currencies (operator policy)

runlet ships the ISO 4217 currency list (codes and minor-unit exponents) and no locale or symbol
data. Because the list changes (currencies are retired and added), the operator controls it in
`config.json`, with no rebuild:

```json
"currencies": { "add": { "XTS": 2 } }
```

- `add`: map of uppercase 3-letter code to its minor-unit exponent (0-4); also overrides a
  built-in code's exponent.
- `disable`: remove codes from the set (an unknown code is an error).
- `allow`: keep only these codes (an unknown code, or an `add` code missing from `allow`, is an
  error).
- A code named in both `add` and `disable` is a startup error.
- `allow` and `disable` are mutually exclusive: setting both is a startup error. `disable` is
  usually the easier choice; `allow` suits a strict allowlist.

Invalid policy, or a `default_currency` outside the effective set, stops the box at startup. A
per-request `config.currency` outside the set fails when money is constructed. For display, format
the JSON `amount` and `currency` on the frontend with `Intl.NumberFormat`.

**`Decimal`** is for non-money numbers (quantities, rates, ratios): `add sub mul div neg abs`,
`round(places, mode)`, `round_to(step, mode)`, `pct(p)`, `clamp(lo, hi)`, `min max`, the same
compares, `to_string()` / `to_number()`. `$std.decimal("0.1").add("0.2")` is exactly `0.3`.

Holds ~28–29 significant digits. Divide-by-zero, currency mismatch, unknown currency, and
overflow throw. **`$` is no longer a bare decimal** — that's `Decimal` now; `.toCents()` →
money `.to_minor()`. The old camelCase names (`isZero`/`isNegative`/`toNumber`) have been
**removed** — use `is_zero`/`is_negative`/`to_number`. See [`docs/05-decimal.md`](docs/05-decimal.md).

### $std.http.get / post / put / patch / delete

HTTP client (requires `config.allowed_hosts`):

```js
function handler(ctx) {
  var users = $std.http.get("https://api.example.com/users", { page: 1 });
  // users = { status: 200, data: [...] }

  var created = $std.http.post("https://api.example.com/users", { name: ctx.name });

  // Optional headers (last arg) — cannot override Content-Type
  var auth = $std.http.get("https://api.example.com/me", null, {
    Authorization: "Bearer " + ctx.token,
  });

  return json(users.data, null);
}
```

**SSRF-guarded (script-controlled target).** Only `http`/`https` URLs are reachable — any
other scheme (`file`/`gopher`/`ftp`/`data`/…) is refused up front and on every redirect hop,
so a cross-protocol redirect is never followed. Private/internal addresses are blocked
(including alt-encoded literals like `2130706433`/`0x7f000001`/`127.1` and IPv6-wrapped forms),
and the client pins the classifier-validated address at connect (no DNS-rebinding TOCTOU). The
guard is **framework-enforced for every `ScriptControlled` capability**, not a per-capability
add-on. The in-engine guard is the first line; a **network-layer egress control** (firewalled
netns / egress proxy) is the recommended independent second line at deploy time (see
`docs/security-hardening.md`) — defense in depth, not a replacement.

### Reaching a database or other service

The box ships no database, cache, queue or mail driver. Run a small service next to the box that
holds the driver and the credentials, allowlist it by `host:port`, and call it with `$std.http`:

```js
// config: { "allowed_hosts": ["localhost:8000"] }
function handler(ctx) {
  var users = $std.http.post("http://localhost:8000/users/active", { limit: 10 });
  return json(users.data, null);
}
```

A named `host:port` entry is the one target that bypasses the private-IP block (no `debug`
needed); every other `http` guard still applies. Object storage (presigned uploads/downloads,
usage counts) follows the same pattern — run a small presign/transfer service next to the box
that holds the store credentials, or compile your own capability. Embedding `runlet-core` as a
library, you can instead compile a driver into your own binary as a `CapabilityDef` — see
[`docs/03-capabilities.md`](docs/03-capabilities.md).

### $std — runtime stdlib (crypto, env, secrets)

The `$std` umbrella groups pure, zero-I/O helpers. `$std.crypto` is **always on** (no config,
like `$`); `$std.env` / `$std.secrets` populate only from `config.sys`. Nothing here does
network I/O or counts against `max_ops`. (Date/time moved to the always-on top-level
[`datetime`](#datetime--immutable-utc-instants--timezone-aware-views) value-util.)

```js
function handler(ctx) {
  // crypto: one-way hashing/signing, IDs, reversible encoders
  $std.crypto.sha256("hello"); // hex
  $std.crypto.hmac("sha256", "key", "msg", "base64"); // hex (default) | base64 | base64url
  $std.crypto.uuid(); // v7 (time-ordered)
  $std.crypto.base64.encode("hi"); // also .base64url / .hex / .url, each .encode/.decode

  return json({ ok: true }, null);
}
```

### datetime — immutable UTC instants + timezone-aware views

`datetime` is an **always-on** value-util (no config, like `$`/`Decimal`): a callable factory
(`$std.datetime(input)` ≡ `$std.datetime.parse`) plus `$std.datetime.now()` / `$std.datetime.parse(x)` /
`$std.datetime.from(parts, zone?)`, and `$std.datetime.date(x)` for a calendar date. A value is an immutable **canonical UTC instant** with chainable,
snake_case methods; a zoned *view* (`in_zone`) re-interprets components/boundaries/formatting in
an IANA timezone without moving the instant. Pure, unmetered. `$std.datetime.now()` is *removed* (not
stubbed) under the deterministic profile.

```js
function handler(ctx) {
  // parse (RFC 3339, RFC 9557 `…[Zone]`, ISO 8601 basic/extended, epoch ms, or a datetime);
  // years 0000-9999; locale strings are NOT guessed
  var d = $std.datetime.parse(ctx.when);

  // components (year/month/day/hour/… weekday ISO 1=Mon, quarter, iso_week, days_in_month)
  d.year(); d.weekday(); d.quarter(); d.iso_week(); // { week, week_year }

  // calendar arithmetic (months/years clamp end-of-month: Jan 31 + 1mo → Feb 28/29)
  var due = d.add({ months: 1 }).end_of("month");   // period boundaries: start_of/end_of
  d.add("P1M2DT3H");                                 // ISO 8601 duration strings work in add/sub
  d.add_business_days(3, { holidays: ["2026-12-25"] }); // your weekend + holidays (default Sat/Sun)
  d.business_days_between(due, { weekend: [5, 6] }); // half-open [start, end); no holiday data ships
  d.diff(due);                                       // { total_ms, total_seconds, days, hours, ... }
  due.diff_span(d, "months").iso;                    // "P1M…" calendar span; d.add(iso) gives back due

  // calendar dates: no time, no zone (due dates, holidays, birthdays)
  var inv = $std.datetime.date("2026-07-10");        // YYYY-MM-DD / YYYYMMDD / 2026-W28-5 / 2026-191 / {year, month, day}
  inv.add({ days: 30 }).iso();                       // "2026-08-09"
  d.to_date("America/New_York");                     // instant → day, zone named on purpose

  // timezone-correct: "end of month in the customer's timezone"
  var local = due.in_zone("America/New_York");
  local.end_of("month").iso();                       // "…-05:00[America/New_York]" (RFC 9557)
  local.add({ days: 1 });                            // calendar units follow local time across DST
  d.format("YYYY-MM-DD HH:mm", "Asia/Tokyo");         // locale-neutral numeric tokens

  return json({ due: due }, null);                   // json() = iso(): lossless, parses back exactly
}
```

### text — immutable string value-util (Pythonic names, JS semantics)

`text` is an **always-on** value-util (no config, like `$`/`Decimal`/`datetime`): a callable
factory `$std.text(input)` returning an immutable string value with chainable, snake_case methods. The
method **names** are Python-flavored renames of native JS string ops; the **semantics** are
JavaScript's (UTF-16 code units for counting/width; Unicode-default, locale-independent casing).
Pure and unmetered — injected identically under the deterministic profile (nothing to remove). It
does human-readable *shaping* (distinct from `$std.crypto`/codec, which is reversible byte
encoding/hashing) and stops short of semantic-domain validation (a future `valid` util owns
`is_email`/`is_phone`; only character-class predicates like `is_digit` live here).

```js
function handler(ctx) {
  // rename passthroughs (Python names, JS behavior):
  $std.text("  Ac-Me  ").strip().lower().value;          // "ac-me"
  $std.text("SKU-0042").removeprefix("SKU-").value;       // "0042"
  $std.text("a.b.c").replace(".", "-").value;             // "a-b-c"  (replaces ALL, like Python)
  $std.text("a,b,c").split(",");                          // ["a","b","c"]  (plain strings)
  $std.text("0042").is_digit();                           // true  (character-class predicate)

  // padding — width is CAPPED (oversize throws, no unbounded alloc):
  $std.text("42").zfill(6).value;                         // "000042"  (sign-aware: "-42".zfill(6) → "-00042")
  $std.text("x").rjust(5).value; $std.text("hi").center(6, "-").value;

  // ERP shaping verbs:
  $std.text("Café Málaga #2").slugify().value;            // "cafe-malaga-2"  (NFD-folds accents; drops non-latin)
  $std.text("4111111111111234").mask().value;             // "************1234"  (lossy DISPLAY, not encoding)
  $std.text("too   many\t spaces").collapse().value;      // "too many spaces"
  $std.text("a very long description").truncate(10).value; // "a very lo…"

  return json({ ok: true }, null);                   // json()/toString → the plain string
}
```

### list / dict — field-name-first collection value-utils

`list` (a table of records) and `dict` (one record) are **always-on** value-utils (no config, like
`$`/`Decimal`/`datetime`/`text`): callable factories `$std.list(input)` / `$std.dict(input)` returning
immutable, chainable collections. The surface is **field-name-first with no callbacks** — every verb
takes a field-name string or a match-by-example object — using the SQL / Shopify-Liquid vocabulary
(`where`/`sort_by`/`group_by`/`column`/`unique`/`sum`, `get`/`pick`/`omit`/`merge`). Pure and
unmetered — injected identically under the deterministic profile (nothing to remove; no random-order
verb exists). The verbs are **value-util-aware**: `sort_by` orders `money`/`decimal` numerically and
`datetime` chronologically (never lexically), and `group_by`/`unique`/`unique_by`/`where` key/match
on a canonical value (`money` by amount **and** currency; `5` and `5.00` are the same value). Column aggregates (`sum`/`avg`/`min`/`max`)
return an exact `Decimal` for a numeric column and a **currency-preserving `money`** for a `money`
column (mixing currencies throws), so a currency column is never float-summed or silently dropped.
`group_by` returns a `dict`; `dict.entries`/`keys`/`values` return a `list`. The engine removes
`Proxy`, so items are read with `.get(i)`/`.at(i)`, not `[i]`.

```js
function handler(ctx) {
  var orders = ctx.orders; // [{ id, status, region, total }, …]

  // filter → sort → select, all by field name (no arrow functions):
  $std.list(orders).where({ status: "paid" }).sort_by("total", "desc").column("id").to_array();

  // exact-money aggregate — 0.1 + 0.2 is exactly 0.3, never 0.30000000000000004:
  $std.list(orders).where({ status: "paid" }).sum("total").toString(); // exact Decimal string

  // group_by bridges to a dict of lists:
  var byRegion = $std.list(orders).group_by("region");
  byRegion.get("US").count(); byRegion.get("EU").sum("total");

  // dict — safe nested read with a fallback, plus reshaping:
  $std.dict(ctx.customer).get("address.city", "—");
  $std.dict(ctx.customer).pick("name", "email").to_object();
  $std.dict(ctx.customer).merge({ tier: "gold" }).to_object(); // last-wins

  return json({ ok: true }, null); // json()/toString → plain array / object
}
```

See [`docs/13-lists-and-dicts.md`](docs/13-lists-and-dicts.md).

### template — deterministic Jinja2 string templating

`template` is an **always-on** value-util (no config, like `$`/`Decimal`/`datetime`/`text`), backed by
the pure-Rust `minijinja` crate (Jinja2 syntax: `{{ expr }}` / `{% stmt %}`). It has **two explicit
escaping modes, no ambiguous default**: `$std.template.html(src)` auto-escapes interpolated values
(invoices, HTML email) and `$std.template.text(src)` emits them verbatim (plain email, SMS, receipts).
Each returns an immutable **compiled template** with `.render(context)`, `.missing(placeholder)`, and
`.fields()`. Undefined merge tags render **empty** by default (rendering never fails on an absent tag);
`.missing("—")` sets a placeholder. The environment carries **no clock/random builtins**, so
`render(source, context)` is pure — injected identically under the deterministic profile. A malformed
template throws a catchable `Error` at construction, never panicking the runtime.

```js
function handler(ctx) {
  // html mode auto-escapes — a customer named "<b>&co" can't break the page:
  $std.template.html("<h1>Invoice for {{ customer }}</h1><p>Total: {{ total }}</p>")
    .render({ customer: ctx.customer, total: "100.00" });

  // text mode is verbatim — for plain email / SMS / receipts, with an invoice-line loop:
  $std.template.text("{% for line in lines %}- {{ line }}\n{% endfor %}").render({ lines: ctx.lines });

  // lenient missing tags + a placeholder, and merge-tag introspection:
  $std.template.text("Hi {{ name }}").missing("customer").render({});     // "Hi customer"
  $std.template.text("{{ first }} {{ last }}").fields();                  // ["first", "last"]

  return json({ ok: true }, null);
}
```

**Backtick gotcha:** in a JS template literal, `${{ x }}` collides with JS interpolation (`${…}`) —
escape a `$` that directly precedes `{{` as `\$` (`` `Total: \${{ total }}` ``), or let the template
emit it (`{{ "$" ~ total }}`). A `{{ x }}` with no leading `$` needs nothing.

See [`docs/14-template.md`](docs/14-template.md).

### check — checksum verification (Luhn / GTIN / ISO 7064)

`check` is an **always-on** value-util (no config, like `$`/`Decimal`/`datetime`/`text`), pure JS with
**no dependency**. `$std.check(value)` wraps a value; each scheme method returns a **boolean** asserting
the value's check digit is *internally consistent* — **never** that the entity is real or registered (a
checksum-valid card/IBAN can still map to no account). Malformed input (wrong length, stray characters,
empty) returns `false` and **never throws**, so it drops straight into an `if`. Standards-anchored and
registry-free: Luhn (ISO/IEC 7812-1), GS1 mod-10 GTIN (ISO/IEC 15420), and ISO/IEC 7064.

```js
function handler(ctx) {
  $std.check("4111111111111111").luhn();       // true   (cards/IMEI; tolerates spaces & hyphens)
  $std.check("4111111111111112").luhn();        // false  (last-digit typo)
  $std.check("4006381333931").gtin();           // true   (EAN-13; also UPC-A/GTIN-8/14)
  $std.check("036000291452").gtin();            // true   (UPC-A)

  // ISO 7064 MOD 97-10 (IBAN/LEI math). For an IBAN, move country+check to the end first:
  const iban = "GB82WEST12345698765432";
  $std.check(iban.slice(4) + iban.slice(0, 4)).iso7064("mod_97_10"); // true

  return json({ ok: true }, null);
}
```

**Deliberate non-goals:** no branded registry/jurisdiction validators (`iban`/`bic`/`vat`, national-ID
tables) — they depend on living data that rots — and no publishing schemes (`isbn`/`issn`). An IBAN's
checksum is reachable via `iso7064("mod_97_10")` on a caller-rearranged string; the primitive holds no
country/registry/rearrangement logic of its own. This is the **final** value-util.

See [`docs/15-check.md`](docs/15-check.md).

**Secrets are use-not-extract** (the multi-tenant guarantee). With
`config.sys = { "env": { "REGION": "us-east-1" }, "secrets": { "SIGNING_KEY": "sk_live_…" } }`:

```js
$std.env.REGION; // "us-east-1"  (plain, returnable)
var sig = $std.crypto.hmac("sha256", $std.secrets.SIGNING_KEY, body); // ✅ handle → one-way sign
String($std.secrets.SIGNING_KEY); // "[secret:SIGNING_KEY]"  (never the plaintext)
$std.crypto.base64.encode($std.secrets.SIGNING_KEY); // ❌ throws — secrets can't be encoded
```

The plaintext never enters JS — it stays Rust-side and is resolved only by the one-way HMAC
sink, so a script can only ever return the `"[secret:NAME]"` placeholder. There is **no**
output scrubber and **no** reveal escape hatch (both evadable/transmit-to-observable). Use
high-entropy secrets. See [`docs/09-std.md`](docs/09-std.md).

## Configuration

> Running it for real? See **[`docs/deployment.md`](docs/deployment.md)** — the production
> hardening checklist (what to set before you point traffic at it, and why).

Optional `config.json` in the working directory. All fields have defaults:

```json
{
  "debug": false,
  "error_debug": false,
  "server": {
    "host": "127.0.0.1",
    "port": 3000
  },
  "engine": {
    "memory_limit": "32mb",
    "max_stack_size": "512kb",
    "timeout_ms": 4000,
    "pool_size": 0,
    "max_script_size": "1mb",
    "max_context_size": 0,
    "max_ops": 1500,
    "max_concurrent_executions": 0
  },
  "scripts_dir": "scripts",
  "tests_dir": "tests"
}
```

| Field                          | Default       | Description                                                                                                                                                                                                                                                                                                                     |
| ------------------------------ | ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `debug`                        | `false`       | **Dev only.** Relaxes the SSRF private-IP block for `http` so localhost/LAN targets work. Never enable in production.                                                                                                                                                                                          |
| `error_debug`                  | `false`       | Include `error.debug` (stack traces + raw driver causes) in system-error responses. **Off by default** (secure by default) — the raw cause can carry internal hostnames/driver detail. `meta.trace_id` is always present and the raw cause is always logged server-side, so support can correlate without it.                    |
| `server.host` / `server.port`  | `127.0.0.1` / `3000` | Bind address and port.                                                                                                                                                                                                                                                                                                   |
| `memory_limit`                 | `"32mb"`      | Max JS heap per execution                                                                                                                                                                                                                                                                                                       |
| `max_stack_size`               | `"512kb"`     | Max native call stack (recursion depth)                                                                                                                                                                                                                                                                                         |
| `timeout_ms`                   | `4000`        | Max wall-clock execution time                                                                                                                                                                                                                                                                                                   |
| `pool_size`                    | `0` (auto)    | QuickJS runtime pool size (0 = CPU cores)                                                                                                                                                                                                                                                                                       |
| `max_script_size`              | `"1mb"`       | Max script source size                                                                                                                                                                                                                                                                                                          |
| `max_context_size`             | `0` (auto)    | Max context JSON size. `0` auto-derives `memory_limit / 8`; explicit values are capped at `memory_limit / 4` (boot fails if exceeded).                                                                                                                                                                                          |
| `max_ops`                      | `1500`        | Max `http` calls, `$std.io.call` calls and `emit` effects per execution (each counted separately)                                                                                                                                                                                                                               |
| `max_output_size`              | `0` (off)     | Max bytes of JSON the handler may return (`0` = bounded only by `memory_limit`). Over the cap fails `422 OUTPUT_TOO_LARGE`. Set in untrusted-script deployments.                                                                                                                                                                |
| `max_concurrent_executions`    | `0` (auto)    | Bulkhead: max in-flight executions. `0` auto-derives `pool_size × 16`. Excess load fast-fails `OVERLOADED` (`503` + `Retry-After`, never `429`). Tune to your downstream connection budget.                                                                                                                                   |
| `max_concurrent_per_partition` | `0` (off)     | Per-partition fairness (per-pod backstop): max concurrent executions per `X-Partition-Key` (or `partition` field). `0` = off. A key over its share fast-fails `PARTITION_OVERLOADED` (`503`, never `429`) even when global capacity remains, so one noisy key can't monopolize a pod. Not a global guarantee — the gateway owns global fairness. |
| `partition_buckets`            | `0` (256)     | Hashed partition buckets (used only when `max_concurrent_per_partition > 0`). More buckets = fewer key collisions.                                                                                                                                                                                                              |
| `allow_wildcard_hosts`         | `false`       | Honor `allowed_hosts: ["*"]` (removes the host allowlist, leaving only the private-IP filter). Off by default: a `*` matches nothing. Never honored while `debug` is on.                                                                                                                                                        |
| `scripts_dir`                  | _(unset)_     | Directory of registered scripts for execute-by-key. Unset = inline `script` only; `key` requests answer `SCRIPT_NOT_FOUND`.                                                                                                                                                                                                     |
| `tests_dir`                    | `tests`       | Directory of `runlet test` case files (`*.json`); a file's key is its path without the extension. Used only by the `runlet test` subcommand. See [`docs/16-testing.md`](docs/16-testing.md). |
| `modules_dir`                  | _(unset)_     | Directory of injectable ES modules for handler `import`. Unset = `import` never resolves. See [ES modules](#es-modules-import--export).                                                                                                                                                                                        |
| `access_token`                 | _(unset)_     | Shared-secret bearer token gating `/execute` (constant-time compared); `/health` and `/metrics` stay open. Required on a non-loopback bind unless `allow_unauthenticated` is set.                                                                                                                                               |
| `assert_network_isolation`     | `false`       | Operator assertion that the bind is reachable only through the gateway. Required to run an SSRF relaxation (`debug`, `engine.allow_wildcard_hosts`) on a non-loopback bind. |
| `allow_unauthenticated`        | `false`       | Explicit opt-out: allow a non-loopback bind with no `access_token` (auth terminated upstream). Without it, an exposed tokenless bind **refuses to start** (fail-closed).                                                                                                                                                        |
| `default_currency`             | _(unset)_     | Last level of the currency cascade (explicit arg → per-request `config.currency` → this). An ISO 4217 code; must be in the effective currency set or boot fails. |
| `currencies`                   | _(unset)_     | Operator currency policy over the built-in ISO 4217 table (see [Currencies](#currencies-operator-policy)). Keys: `add`, `allow`, `disable`. Read at startup: change it by restarting, not rebuilding. |
| `timeout_retryable`            | `true`        | Whether a wall-clock `TIMEOUT` is classified retryable (`true ⇒ 503` retry, `false ⇒ 422` park). The box can't tell a slow dependency from a slow algorithm — flip it `false` for compute-heavy deterministic workloads. Governs **only** `TIMEOUT`; `MEMORY_LIMIT`/op-cap stay non-retryable (`422`) regardless.                |
| `retry_after_seconds`          | `1`           | Seconds advertised in the `Retry-After` header on a retryable `503`/`500` (capacity, dependency outage, retryable timeout). The status says "retry", this bounds the backoff.                                                                                                                                                   |

Size fields accept `"8mb"`, `"256kb"`, `"1gb"`, or plain numbers in bytes.

**Context vs. memory.** Parsing a JSON context into JS objects costs ~4× its text size in heap, and a typical transform needs ~6×. So `max_context_size` is tied to `memory_limit`: leave it `0` and it auto-derives `memory_limit / 8` (room to parse _and_ process the input), while any explicit value is hard-capped at `memory_limit / 4` — the point past which a context can't even be parsed. Change `memory_limit` and the context limit follows; to handle larger contexts, raise `memory_limit` rather than lifting the context cap alone.

## Sandbox

Every execution runs in an isolated QuickJS context with:

- Memory limit (configurable)
- Stack size limit (configurable)
- Execution timeout with interrupt handler
- `eval()` and `Proxy` removed from globals
- Fresh context per request (no state leaks)
- HTTP host allowlist per request
- Operation rate limiting per execution
- Input size validation

## Run and test scripts locally

`runlet run` executes one script in-process and prints the envelope; `runlet test` runs JSON test
cases against your registered scripts, offline, with `$std.http` served from fixtures, and exits
non-zero on a mismatch.

```sh
runlet run billing/quote --context ctx.json
runlet test            # every file under tests_dir (default: tests/)
runlet test billing    # only test files whose key starts with "billing"
```

A test file `tests/billing/quote.json` tests the script `billing/quote`; see
[`examples/pricing-tests`](examples/pricing-tests) for a working project and
[`docs/16-testing.md`](docs/16-testing.md) for the file format, fixtures, live cases and exit codes.

## Testing

```sh
# Start backing services (local httpbin)
docker compose up -d

# Run the test suite (starts the server itself if one isn't running)
python tests/test_simple.py

# Stop the test backend (httpbin)
docker compose down
```

## Architecture

```
HTTP request
  -> axum handler (async)
    -> spawn_blocking (off tokio thread pool)
      -> acquire pooled QuickJS runtime
        -> fresh Context per request
          -> inject json() bridge
          -> inject $std.http.* (if allowed_hosts)
          -> eval user script
          -> remove eval/Proxy
          -> call handler(context)
        <- extract JSON result
      <- release runtime to pool (GC first)
    <- attach meta (sizes, timing, per-capability metrics)
  <- {data, error, meta} response
```

## License

MIT
