## Context

`ErrorSource` (`runlet-core/src/errors.rs`) is a closed enum: `Request`, `Engine`, `Handler`, `Api`, plus six
driver variants left over from before byo-capabilities (`Db`, `Mongo`, `Mail`, `Redis`, `Amq`, `Auth`).
Capability failures cross the JS boundary as a `__runlet` tag (`{error, code, retryable, owner, source,
details?}`); `engine/classify.rs::read_capability_tag` maps `tag.source` through `ErrorSource::parse` and
returns `None` — i.e. *script error* — for anything else.

Sources of tags today:

| Producer | `source` written | Classifies as capability? |
|---|---|---|
| `EgressError::to_tag_json` (backend failure) | whatever the embedder passed to `EgressError::new` | only if a legacy driver name |
| mux `resource_not_found_json` / `ssrf_block_json` / `deny_json` | `call.name` (script-chosen) | only if a legacy driver name |
| `http` in-band error | `api` (never thrown) | n/a — returned as data |
| `channels.rs` engine fault | `engine` | yes |

So every composed capability with a modern name (`kv`, `orders`) loses classification, and the shipped
example is affected.

## Goals / Non-Goals

**Goals:**
- A composed capability's errors always classify as capability errors, with `source` = its registered name.
- The mux, not the backend, decides `source` (one owner, cannot drift).
- `source` values stay operator-bounded (registered names + fixed set) — never a script-chosen string.
- `http`'s `api` source and message unchanged.

**Non-Goals:**
- Per-capability custom messages (a `CapabilityDef` hook for `message`). Generic text is enough; `code` +
  `details` carry the specifics. Can be added later without breaking anything.
- Renaming `api` → `http` (see Open Questions).
- Preventing a script from forging a tag for a *registered* name (see Risks).

## Decisions

### D1 — `ErrorSource` becomes fixed variants + `Capability(Arc<str>)`

```rust
pub enum ErrorSource { Request, Engine, Handler, Api, Io, Capability(Arc<str>) }
```
Serialized as a plain lowercase string (hand-written `Serialize`: fixed variants → their tag, `Capability(n)`
→ `n`). Loses `Copy` (now `Clone`); call sites are few (`gates.rs`, classify, tests).

*Alternatives:* (a) `source: String` everywhere — drops the type distinction the classifier needs and lets
any string through; (b) keep the enum and add variants per capability — impossible for embedder-defined
names. Registered names are already `Arc<str>`-cheap in the registry, so `Arc<str>` avoids per-error
allocation.

### D2 — The mux stamps the source; `EgressError` loses its `source` field

`call_backend` already knows `call.name`. It builds the tag with `source = name` from the
`EgressError`'s `code`/`message`/`retryable`/`owner`/`details`. `EgressError::new(code, message)` drops the
first argument. Mux-generated faults use the registered name when `routes` contains it, else the fixed
`io` source.

*Alternatives:* keep `source` on `EgressError` but overwrite it — leaves a field that silently does nothing
(violates "one canonical way"); keep it and validate it equals the name — pointless ceremony since the mux
has the answer. API break is acceptable pre-1.0 with one known embedder (`CONSUMER_NOTES.md`).

### D3 — Classifier resolves against fixed sources + the registry

`read_capability_tag` accepts `tag.source` if it is a fixed source (`request`/`engine`/`handler`/`api`/`io`)
or a name in the invocation's `CapabilityRegistry` (already reachable via `ExecParams.registry`); anything
else stays a script error. This keeps `source` bounded and keeps today's "unknown source ⇒ script error"
rule for hand-thrown junk.

*Alternative:* accept any non-empty string — unbounded, script-controlled values in a field gateways may log
or label on.

### D4 — One generic message per kind

`capability_message`: `Api` → `"upstream request failed"`; `Capability(_)` and `Io` →
`"capability request failed"`. Raw backend text stays in `debug.raw` (gated), as today.

### D5 — Fixed source tags are reserved capability names

`CapabilityRegistry::build` rejects a def named `request`/`engine`/`handler`/`api`/`io`
(`RegistryError::ReservedName`), so a capability's errors can never be mistaken for the box's own.
Found during apply: without it, a def named `engine` would classify as an engine-sourced error.

## Risks / Trade-offs

- [Wire break for embedders branching on `source == "db"`] → called out as BREAKING in proposal and
  `CONSUMER_NOTES.md`; the stock server registers no defs, so HTTP-only users see no change.
- [A script can still throw a hand-made `__runlet` tag naming a registered capability] → same exposure as
  today with `"db"`; the script can only mislabel its *own* failure (owner/retryable are equally forgeable
  today). Not widened by this change. A nonce-based provenance check is possible later if needed.
- [Losing `Copy` on `ErrorSource`] → mechanical `.clone()` at a handful of sites; clippy will flag them.
- [A metric labels by source] → task checks; registered names are operator-bounded, so cardinality is safe.

## Migration Plan

Single PR: core enum + mux + classifier + tests + example + docs together. No compatibility shim
and no `CONSUMER_NOTES.md` entry: there are no consumers (user decision during apply). Rollback =
revert the PR.

## Open Questions

- `docs/99-errors.md` lists the http source as `http`, but the wire value is `api`. This change keeps `api`
  and fixes the doc; renaming to `http` would be a separate wire break with no current benefit.
