# Reach a database, cache or your own service 🔌

The box ships **two built-in super-powers**: `http` (talk to the internet, or to a service you
allowlist) and `s3` (signed upload/download links). It has **no** database, cache, queue or mail
driver, and it holds **no** passwords. There are two ways to reach everything else:

```
 (a) http → a local service          (b) your own binary
     you run a small service             a Rust CapabilityDef
     that holds the driver + creds;      + your driver/creds,
     the box calls it over http          compiled into your own process
```

### (a) Reach a service over `http`

Run a small service next to the box (yours, or an off-the-shelf one) that holds the driver and the
credentials, and call it with the `http` built-in. To reach a **co-located** service like
`localhost:8000` **safely in production**, add it to `config.allowed_hosts` as `host:port`:

```json
{ "config": { "allowed_hosts": ["localhost:8000"] } }
```

```js
function handler(ctx) {
  const r = $std.http.post("http://localhost:8000/orders/get", { id: ctx.id });
  return json(r.data, null);
}
```

An explicit `host:port` entry is the one production-safe way to reach a local address — it lifts
the private-IP block **for that exact target only**. (The blanket `debug` switch also lifts it, but
for *everything* — keep that for local development, never production.) Every other guard still
applies: the host must be allowlisted, redirects are re-checked, and the whole run is bounded by
`timeout_ms`.

This is the only path in the stock `runlet` server.

### (b) Compile your own capability into your own box

`runlet` is a library. Build your own binary that composes a `CapabilityDef` (a JS wrapper + a
trust declaration + an in-process `Egress` backend). Your driver and your credentials live in
**your** process; the wrapper calls `$std.io.call("<your-name>", action, payload)`, which the box
routes in-process to your backend. See
[the composable-core design](design/composable-core.md).

#### A worked example you can fork: `kv`

There is a tiny, runnable one in the repo — an in-memory key/value store, the "hello world" of
capabilities. Run it:

```
cargo run -p kv-capability
```

It builds a host with a `kv` capability, runs a handler that does
`$std.kv.set("name", "Ada")` then `$std.kv.get("name")`, and prints the result. The whole thing
is one file: [`examples/kv-capability/src/main.rs`](../examples/kv-capability/src/main.rs).

A capability is really just **four pieces that have to agree**:

```
  handler (JS)          wrapper (JS)            the mux            backend (Rust)
 $std.kv.get(k) ──▶ io.call('kv','get',…) ──▶ routes 'kv' ──▶  KvBackend::call("get")
       ▲                    │                    │                     │
       └──── "Ada" ─────────┴──── {value:"Ada"} ─┴───── {"value":"Ada"} ┘
```

The magic is the **action token**: `'get'` / `'set'` is the *same* `snake_case` word in the JS
wrapper and in the backend's `match`. If they don't match, the call can't route.

```
   wrapper says…                backend answers…
   io.call('kv','get',…)  ⇄     match action { "get" => …, "set" => … }
              └────────── must be the same word ──────────┘
```

**Make it yours — change these spots** in `examples/kv-capability/src/main.rs`:

1. **The name** — `"kv"` in the `CapabilityDef::new(...)` call and in `io.channel('kv')`.
2. **The actions** — the `'get'`/`'set'` verbs in the JS wrapper and the matching `match` arms.
3. **The backend body** — swap the `HashMap` for your real driver (a DB client, an HTTP call).
4. **The wrapper methods** — the JS functions your handler will call (`get`, `set`, …).
5. **The `.d.ts`** — the type fragment so script authors get autocomplete.

Pick `Trust::OperatorSupplied` when the target comes from your config (like `kv`), or
`Trust::ScriptControlled(...)` when the script chooses the address (then the framework SSRF-guards
it for you).

## How `$std.io.call` works (library embedders only)

`$std.io.call(name, action, payload)` is the in-process channel every composed capability's JS
wrapper uses. It only exists when your binary registers a `CapabilityDef` **with a backend** and
enables it for the run:

- A `CapabilityDef` without a backend is a **build error** — there is no fallback route.
- A name that isn't registered and enabled is stopped with `RESOURCE_NOT_FOUND` before anything
  happens.
- Every call is metered, counted against `max_ops`, and bounded by the run's deadline — a
  capability author can't opt out.

The stock `runlet` server registers no `CapabilityDef`, so scripts there see `$std.http` and
`$std.s3` only.

---

Method names on any capability are `snake_case` (`find_one`, not `findOne`). Values that don't fit a
JS number exactly (big integers, decimals) should come back as **strings** — use the always-on
[`$` / Decimal](05-decimal.md) helper for exact math.

**Next:** [`$` — Exact Decimal Math →](05-decimal.md)
