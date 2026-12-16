# Composable capability core

`runlet-core` is a minimal, publishable logic host. A capability is a first-class value a
consumer composes onto the host at build time — not a compile-time-baked module wired into
`engine.rs`. This is the design record for that model (change `composable-capability-core`);
the abstract behavior contract lives in
`openspec/.../specs/capability-registry/spec.md`, and the per-decision rationale (D1–D12) in
that change's `design.md`.

## The model

- **`CapabilityDef`** (`capability.rs`) — one capability as data: a unique `name`, its JS
  wrapper source, an editor `.d.ts` fragment, a mandatory `Trust` declaration, and a
  locally-bound `Arc<dyn Egress>` backend (required — a def without one fails `build()` with
  `RegistryError::MissingBackend`).
- **`LogicHost::builder(...)`** — accumulates defs and `build()`s
  a single **non-generic** `LogicHost` (D1). Capabilities are held as data (`Vec` / `HashMap`),
  never a type parameter, so adding or removing a capability never changes a downstream
  signature. Duplicate names are rejected at build, before any request is served.
- **The egress mux** (`CapabilityRegistry::dispatch`) — every `$std.io.call(name, action, payload)`
  routes by `name` to that def's in-process backend. There is **no fallback route**: a name that
  is not registered, or not enabled for this invocation, fails `RESOURCE_NOT_FOUND` before any
  I/O — the box grants no authority the embedder did not wire.
- **Per-invocation opt-in** — a registered def's wrapper is injected only when the embedder lists
  its name in `CapabilitySet.io` (and only under `Profile::Full`); `$std.io` itself is injected
  only when at least one registered def is enabled. The stock `runlet` server registers none.

## Complete mediation and the enumerated bypass surface (D9)

The mux is a reference monitor: every registered-capability call passes central enforcement —
the op-count limit, per-op metering, deadline propagation, error-taxonomy mapping, and the SSRF
guard for `ScriptControlled` targets. **It fails closed**: if its own enforcement cannot be
evaluated (a trust-policy hook errors _or panics_), the call is denied, never dispatched.

Complete mediation is only complete if the bypasses are named. The authorities reachable from a
script that do **not** pass the mux are, exhaustively:

| Authority        | Where it lives                                 | Why it bypasses the mux                               | Its own control                                                                                                       |
| ---------------- | ---------------------------------------------- | ----------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| `http`           | in-engine (`http.rs`), script-controlled URL   | carries in-engine reqwest code, not an egress backend | the SSRF guard (allowlist + private-IP block + connect-time DNS pinning) is applied in-module and cannot be forgotten |
| wall clock       | ambient JS (`Date`, `Date.now`)                | JS runtime primitive, not a capability                | removed under `Profile::Deterministic` (see below)                                                                    |
| entropy / RNG    | ambient JS (`Math.random`), `$std.crypto.uuid` | JS runtime primitive                                  | removed under `Profile::Deterministic`                                                                                |
| `datetime` clock | `$std.datetime.now`                            | injected utility, not I/O                             | removed under `Profile::Deterministic`                                                                                |
| process exit     | not exposed                                    | QuickJS has no host process access                    | n/a                                                                                                                   |

Adding any new authority to this list is a reviewed change, not an implementation detail.

### Deterministic profile _removes_, it does not gate

`Profile::Deterministic` injects **no** registered I/O capability and no `io` mux at all, and it
`delete`s the ambient nondeterministic surfaces (`Math.random`, `Date.now`, `$std.datetime.now`,
`$std.crypto.uuid`) rather than replacing them with throwing stubs — the WASI lesson that a
present-but-gated authority gets un-gated by a later refactor. After the sanitizer runs,
`typeof Math.random === "undefined"`: the property is gone, with no closure left holding the real
function to re-reach. The one exception is `new Date()` (no args), which is a constructor path
rather than a property; it is blocked by swapping in a constructor that throws on the zero-arg
call, so the wall clock is still structurally unreachable (there is no residual property to
reach).

The removal is **split by surface** (since the `lazy-std-injection` change): the JS builtins that
are not `$std` members (`Math.random`, no-arg `Date()`) are still deleted by the post-eval
`js/determinism.js` pass, but the prunable `$std` members (`$std.datetime.now`, `$std.crypto.uuid`)
are pruned **inside the lazy builder** — under `Profile::Deterministic` the builder constructs the
already-pruned variant on first access, so the post-hoc pass never has to _read_ `$std.datetime`/
`$std.crypto` (which would force-build a member the handler may never touch). See `js/determinism.js`,
`engine.rs`'s `build_unit_sources` + `deterministic_build_omits_ambient_authorities`.

### Lazy `$std` materialization (`lazy-std-injection`)

The `$std` value-utils (`decimal`/`money`/`crypto`/`env`/`secrets`/`datetime`/`text`/`list`/`dict`/
`template`/`check`) are **built lazily, on first access within a request**, not eagerly per request.
Each is a non-configurable getter-only accessor on `$std` (`js/std_lazy.js`); the cheap native FFI
bridges (`__decimal`/`__sys`/`__template`) stay eager, and only the expensive wrapper IIFE is
deferred. On first read the native `__stdBuild(key)` parses+executes the wrapper into a fresh scratch
realm (whose prototype is the real `$std`, so a wrapper's `$std.<dep>` read fires _that_ member's
getter — resolving inter-member deps on demand), the result is deep-frozen, memoized, and returned;
an untouched member is never built. The projected `$` global funnels through the same accessor
(`$ === $std.money`), and `Object.freeze($std)` locks the container without firing any getter. This
is observationally identical to the old eager injection (identity, deep-freeze, determinism prune,
gating all preserved) but makes the per-request bootstrap usage-weighted: a util-free handler dropped
from ~5.0 ms to ~1.1 ms (~4.6×). It does **not** change the per-request isolation model — each request
still runs in a fresh `Context`; laziness only changes _when_ a member is built _within_ a request.

### Bytecode-precompiled injected surface (`precompile-injected-js-bytecode`)

Lazy materialization cut _how many_ wrappers get built per request; this change cuts the cost of
building each one — and of the always-injected framework scaffolding — by **loading precompiled
`QuickJS` bytecode instead of re-parsing source**. The injected framework scripts (`std.js`,
`bridge.js`, `ffi.js`, `std_lazy.js`, `std_project.js`, `std_freeze.js`) and the
profile/request-independent value-util build-units (decimal/money/text/list/dict/template/check +
`datetime`'s two profile variants) are compiled to module bytecode **once at pool warm-up**
(`inject::compile_surface`, stored on `JsPool`) and loaded into each fresh context via the audited
self-produced-bytecode `Module::load` (`classify::eval_surface_bytecode`). `sys` stays source-parsed
(its wrapper body carries per-request env/secrets). rquickjs 0.12 serializes bytecode only for ES
_modules_, so each classic-script injection unit is loaded as a tiny side-effect module — behavior
is byte-identical because the scripts install via explicit `$std.`/`globalThis.` assignment (proven
by an equivalence golden test across both profiles).

This is **compiled-code reuse, never state reuse**: every request still gets a fresh `Context`, so
no global or prototype mutation survives forward (a cross-request no-leak test guards this). A
same-host A/B (`RUNLET_DISABLE_SURFACE` toggles the source-parse fallback) measured, Docker/musl:
compute-only **1.52×**, one-util **2.19×**, heavy-util **2.47×** — real business handlers (money/
datetime) see ~2×. Orthogonally, per-release `run_gc` became amortized (one sweep per
`GC_EVERY_N` releases) to take a full heap walk off every request's tail.

## Two mechanics this change pinned down

`design.md` left two details to implementation; both are recorded here.

1. **`CapabilityDef.backend` is mandatory at build.** The field is set with `.with_backend(egress)`;
   `CapabilityRegistry::build` rejects a def without one (`RegistryError::MissingBackend`). (The
   earlier optional-backend + fallback-egress design existed to route names to the `fabricd`
   broker; it was removed on `drop-egress-broker`.)

2. **`Trust::ScriptControlled(SsrfPolicy)` carries a payload target extractor (elaborates D4).**
   The mux sees only an opaque `(name, action, payload)` — it cannot know which host an
   egress-routed capability will reach. So `SsrfPolicy` pairs a host allowlist with a
   `TargetExtractor` (`Fn(&payload) -> Result<Option<Target>, String>`): the def author declares
   how to pull the outbound `(host, port)` out of the payload, and the framework then applies the
   same allowlist + private-IP block `http` applies — pre-connect, inside the mux. `Ok(None)`
   means the action has no outbound target (allowed); `Err` denies fail-closed. No standard
   capability is script-controlled-through-the-mux (`http` is in-engine), so this powers the
   extension point; a config-named target (a database the operator configures) is
   `OperatorSupplied` (no SSRF restriction).

## Residual risk: cross-capability confused deputy

The per-capability trust model is individually correct and jointly bypassable: a script can read a
secret through an `OperatorSupplied` capability (`db`) and exfiltrate it through a
`ScriptControlled` one (`http`), because all capabilities share one JS heap. No type prevents
this; it is the same trust the operator already extends by injecting the credential. Documented as
a known residual, not a solvable framework property — cross-capability taint tracking would be a
separate, much larger proposal.

## Extending: a custom box

A custom binary composes exactly the capabilities it wants and binds their backends in-process,
without forking core. A `CapabilityDef` is `new(name, js_wrapper, dts_fragment, trust)
.with_backend(egress)`:

```rust
use runlet_core::{CapabilityDef, LogicHost, Trust};

// A capability whose backend runs in-process (your driver + creds, implementing
// runlet_core::egress::Egress).
let my_pg = CapabilityDef::new(
    "db",
    include_str!("js/db.js"),      // routes through $std.io.call('db', <action>, payload)
    include_str!("js/db.d.ts"),    // travels with the capability (D11)
    Trust::OperatorSupplied,       // targets from operator config → no SSRF guard
).with_backend(Arc::new(my_in_process_db_backend));

let host = LogicHost::builder(pool, script_registry, settings)
    .capability(my_pg)
    .build()?;                     // duplicate names or a missing backend error here (D1)
```

Each invocation then enables the names it may use via `CapabilitySet { io: &["db"], .. }`. A
runnable version is [`examples/kv-capability`](../../examples/kv-capability/src/main.rs).

A `ScriptControlled` capability instead declares `Trust::ScriptControlled(SsrfPolicy::new(allowlist,
extractor))`, and the mux applies the SSRF guard pre-connect. Per-capability metrics surface under
`meta.io.<name>`; regenerate `container/types.d.ts` with `runlet_core::generate_types_dts` (a golden
test guards drift). The stock `runlet` binary composes **no** `CapabilityDef`: it exposes `http`
only.
