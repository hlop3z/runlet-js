# The diagnostic log channel — `log.*`

A sandboxed `handler(ctx)` has **no `console`**. A script author is blind to intermediate values,
and a failing run leaves no trace of _why_ it behaved as it did. `log.*` is the first-class
diagnostic primitive that fills that gap — structured, leveled, lossy, and returned on the
response for the gateway to route.

```js
function handler(ctx) {
  log.info("charged {user} {amount}", { user: ctx.id, amount: "10.00" }); // → "charged 42 10.00"
  const l = log.with({ requestId: ctx.reqId }); // bound context on every entry from `l`
  if (retrying) l.warn("retrying attempt {n}", { n });
  return json({ ok: true });
}
```

## Why `log.*`, not `console.log`

`console` carries the mental model "prints to a stream you own." A stateless box behind a gateway
cannot honor that: output is _captured_, _policy-routed_, and _sometimes dropped_. A dedicated
`log` global with explicit levels (`trace`/`debug`/`info`/`warn`/`error`) names the thing honestly
and avoids dragging in `console.error`/`console.table`/… expectations that lie about where output
goes. (D1)

## `log` vs `emit` — two different jobs

They look similar (both capture a per-invocation buffer, both survive a throw) but their _policies_
diverge on every axis, which is why they are two primitives, not one:

|             | `emit(kind, value)`               | `log.<level>(template, props)` |
| ----------- | --------------------------------- | ------------------------------ |
| Audience    | the **platform** (record/act)     | the **developer** (diagnose)   |
| Delivery    | always-on, never dropped          | level-filtered, **lossy**      |
| Determinism | inside the reproducible `effects` | **outside** `data`/`effects`   |
| Disposition | the host authorizes/performs      | returned; the gateway routes   |

Rule of thumb: **`emit` is what the run _did_; `log` is how it _went_.** Billing/audit/intent →
`emit`. "Why did this return 3?" → `log`.

## Message templates (Serilog), not a flat string

`log.info("charged {user} {amount}", { user, amount })` captures the **template**, the **named
properties**, and a **rendered message**. You get a human-readable line _and_ queryable structured
fields from one call: a playground panel can color by level and render the key/values, and a future
indexed sink can filter on `user` without reparsing strings. The `{name}` substitution happens in
JS (where the properties object already lives — no Rust-side reparse); an unknown placeholder is
left verbatim. (D2)

`log.with({ ... })` derives a logger whose bound context is merged into every subsequent entry
(Pino-style child). On a key collision the **per-call property wins** over the bound value — the
most-specific value at the call site. (OQ3)

## One sink: the response — the gateway routes

The script calls `log.info(...)`; the box captures the entry and returns it. There is exactly one
box-side sink:

- **The response.** Every captured entry comes back on the `/execute` response as a top-level
  `logs` list (omitted when nothing was logged), with **capture-on-failure** so a log-then-throw run
  still returns its trail. No header or flag is needed: the only caller is the gateway, so a
  "trusted capture" switch would add nothing.

Everything beyond that is **gateway policy**: show the list in a playground, ship it to a per-tenant
log store, or drop it before an end user sees it. The script can never pick a sink, because the
`log` API exposes none. The box's own stdout carries operational logs only, never script entries.

(An earlier design streamed entries to a per-tenant `events.rs` channel and mirrored them only when
a trusted gateway header asked; both were removed in `drop-edge-trust` — routing is the gateway's
job, and a box-side stream duplicated it.)

## The level floor is checked first (Pino's cost trick, D6)

A `config.log_level` floor (default **`info`**, the industry production default) is checked in the
JS wrapper **before** merging context or serializing properties, so a stripped `log.debug` is
nearly free on the always-on hot path. A request MAY **lower the floor for itself** with the
optional `log_level` body field (OQ2, Lambda's model), so production stays `info`+ while a
playground run gets `debug`/`trace`; an unknown level name is a `400 MALFORMED_REQUEST`.

## Bounds — Vercel's per-request triad (D7/OQ4)

Per execution: **256 entries**, **256 KB/entry**, **1 MB total** (the total binds first). A call
past the count or total cap records nothing; an oversize entry is truncated — its properties become
a `{"truncated":true}` marker (like Cloudflare Workers' `$cloudflare.truncated`) and its message is
trimmed to a char boundary. All three are configurable (`max_log_entries` /
`max_log_entry_bytes` / `max_log_total_bytes`).

## Determinism — outside the reproducible contract (D8)

Logs never influence `data`/`effects`. Ordering is a deterministic **`seq`** counter (safe under
`Profile::Deterministic`); a relative **microsecond `offset_us`** is attached **only** under
`Profile::Full`, since the deterministic profile strips the clock. A deterministic script is often
exactly the one you want to debug, so logging under it is allowed — just without timing, and with
byte-identical outputs across runs.

## Build, not adopt (the dependency decision)

No new dependency. The Message Templates model is a language-neutral _spec_ with no Rust
implementation, and `tracing`/`slog` target _Rust-side, compile-time_ logging — whereas our events
originate dynamically from **JS calls in QuickJS** and must be captured into a per-invocation buffer.
Bridging them through `tracing` + `tracing-capture` is more machinery than capturing structured
entries directly and fights tracing's compile-time-fields model. We adopt the _design_ (Message
Templates semantics + tracing's level model + Serilog sinks + Pino's cost/child ideas), not a
crate. The engine FFI reuses the vetted string-in/JSON-string bridge `emit` and every capability
already use; the response field rides the same envelope as `effects`.

## Deliberate non-goals

- **Durable / guaranteed delivery** — logs stay lossy (observability-grade).
- **Any box-side routing** — per-tenant streams, customer-owned external sinks (Fastly
  BYO-endpoint style). The gateway owns routing.
- **Log-based metrics; nestable tracing spans** (the box no longer emits spans at all — only
  JSON log lines and Prometheus metrics).
- **The playground UI itself** (the gateway owns it).
