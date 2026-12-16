## Why

The error taxonomy still hardcodes the driver-era capability sources (`db`/`mongo`/`mail`/`redis`/`amq`/`auth`)
that left the box on the byo-capabilities change. A `__runlet` tag whose `source` is not one of those names
is silently downgraded to a *script* error, so under the bring-your-own model:

- a composed `CapabilityDef` must impersonate a removed driver (`"db"`) for its failures to classify as
  capability errors — the core's own test (`EchoEgress` for capability `orders`) does exactly that;
- the shipped `examples/kv-capability` tags `"kv"`, so every one of its errors surfaces as `type: "script"`,
  owned by the developer;
- the mux's *own* faults (`RESOURCE_NOT_FOUND`, `IO_SSRF_BLOCKED`, `IO_ENFORCEMENT_FAILED`) are tagged with
  the capability name, so for any non-legacy name they too degrade to script errors when uncaught.

`docs/99-errors.md` already promises `source` is "a capability your embedder composed" — the code does not.

## What Changes

- `error.source` for a capability error SHALL be the **registered capability name** the call was routed to,
  stamped by the mux — not a value the backend picks from a fixed list.
- The fixed driver variants (`Db`, `Mongo`, `Mail`, `Redis`, `Amq`, `Auth`) and their per-driver messages are
  removed. Composed capabilities get one generic, secret-free message (`"capability request failed"`).
- The built-in `http` capability keeps its `api` source and `"upstream request failed"` message unchanged.
- Mux-generated faults for a composed capability classify as `type: "capability"` (status from `retryable`),
  not as script errors.
- **BREAKING (wire):** clients that branched on `error.source == "db"` (etc.) for a composed capability now
  see that capability's name. Pre-1.0; the stock server registers no `CapabilityDef`, so only embedders are
  affected.
- **BREAKING (Rust API):** `EgressError` no longer carries a caller-chosen `source`; `EgressError::new`
  drops that argument. The single known embedder updates in lockstep (`CONSUMER_NOTES.md` entry).

## Capabilities

### New Capabilities

_None._

### Modified Capabilities

- `capability-registry`: adds the requirement that capability errors carry the registered capability name as
  their `source` and always classify as capability errors (including the mux's own faults).

## Impact

- **Code:** `runlet-core` — `errors.rs` (`ErrorSource`, `DynamicFault`), `engine/classify.rs` (tag parsing,
  `capability_message`), `engine/types.rs`, `egress.rs` (`EgressError`), `capability.rs` (mux stamps source),
  `engine/egress_tests.rs`; `runlet` handler call sites that construct `ErrorSource` (`gates.rs`,
  `log_mirror_tests.rs`); `examples/kv-capability`.
- **Docs:** `docs/99-errors.md` (example + `source` table), `crates/runlet-core/CONSUMER_NOTES.md` (new
  breaking item), `docs/design/composable-core.md` if it describes source tagging.
- **No dependency changes.** No config changes. Metrics unaffected unless a metric labels by source (checked
  in tasks; capability names are operator-bounded, so cardinality stays safe).
