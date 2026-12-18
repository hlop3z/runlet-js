# Money boundary & organization-owned currency data — design

Date: 2026-12-17 · Branch: `feat/money-boundary` · Status: draft for approval

## Intent

Make money values standards-correct at the point they leave the sandbox, and stop runlet from
owning reference data that changes over time.

Three problems, found by auditing money against ISO 4217, ISO 20022, I-JSON (RFC 7493) and Unicode
CLDR:

1. **Over-precision leaks out.** `mul`/`div` keep full precision (correct while calculating), but
   `toJSON`/`toString` then emit that raw amount: `$("19.99","USD").mul("1.075")` serializes as
   `{"amount":"21.48925","currency":"USD","minor_units":2149}`. ISO 20022 forbids more fraction
   digits than the currency's minor unit, and `amount` contradicts `minor_units`.
2. **`format()` is not CLDR-conformant and is ambiguous.** A hardcoded symbol table maps seven
   currencies to `$`, and it does not pad (`USD 5` → `$5`).
3. **The ISO 4217 code list is baked into the binary and is already stale** (BGN moved to List
   Three on 2026-01-01 by Amendment 180; XCG replaced ANG in 2025). Fixing that requires a rebuild.

## Governing principles (from the user)

- **Standards, not market preference:** judge against ISO / IETF RFC / CLDR / established
  industry practice; label rules normative (N), recommended (R) or convention (C).
- **No volatile data in the binary:** follow the standards' *rules*; reference data that changes
  (code lists, locale symbols) is supplied by the organization or left to it. The system must not
  need a rebuild when the world changes.

## Goals

- Every outward representation of a money value has exactly the currency's minor-unit digits, and
  `amount` and `minor_units` always agree.
- `format()` produces an unambiguous, locale-neutral string with no symbol data.
- The operator can add currencies, change exponents, restrict or retire codes via `config.json`,
  with a restart and no rebuild.
- Zero configuration still works: `$(5, "USD")` behaves as today.

## Non-goals

- Localized display (symbols, `5,00 €`, grouping separators, CLDR locale patterns). That belongs
  to the organization's frontend (e.g. `Intl.NumberFormat`). runlet will not ship CLDR data.
- Per-request currency policy. Currency data is organization-level (operator config only); the
  existing per-request `config.currency` default is unchanged.
- FX rates (already caller-supplied), cash rounding (CHF 0.05; already available via
  `Decimal.round_to`), numeric ISO 4217 codes, `minor_units` > 2^53 as a string.
- The bundled tzdb has the same rebuild-on-change weakness; it is a separate future discussion.

## Anti-goals

- A silent default currency or exponent for an unknown code (a typo like `"USX"` must throw).
- Rounding during arithmetic (accumulates error in interest/tax chains).
- Any per-request cost (CPU or injected bytes) for a deployment that does not configure
  currencies.

## Approaches considered

**Currency data source**

- **A — built-in defaults + operator overrides (CHOSEN).** Current exponent table stays as
  defaults; `config.json` can add/override, allow-list, or disable codes. Works with zero setup;
  stale defaults are harmless because config wins.
- B — organization supplies everything. Purest, but `$(5,"USD")` fails until configured.
- C — syntax-only (any `[A-Z]{3}`, default exponent 2). No list at all, but typos silently
  become currencies.

**When money rounds to the minor unit**

- **S1 — round once at the output boundary (CHOSEN).** Full precision during calculation;
  every outward form uses one rounded, padded value. Matches the "round at the boundary"
  practice (R) and ISO 20022 (N).
- S2 — round after every operation. Error accumulates across chained operations.
- S3 — throw at output if unrounded. Strict, but breaks scripts at their last step.

## Design

### 1. Outward canonical string (S1)

One internal helper produces the **outward amount string**: the exact amount rounded to the
currency exponent with `half_up` (C: commerce convention; already the money default; authors who
need another mode call `round(mode)` first), then **padded** to exactly that many fraction digits.

| Member | Before | After |
|---|---|---|
| `toJSON()` → `amount` | raw (`"21.48925"`, `"5"`) | outward string (`"21.49"`, `"5.00"`) |
| `toJSON()` → `minor_units` | rounded from raw | unchanged value; now always equals `amount × 10^exp` |
| `toString()` / `to_string()` | raw | outward string |
| `format()` | `"$21.49"`, `"$5"` | `"USD 21.49"`, `"USD 5.00"`, `"USD -3.10"`, `"JPY 500"` |
| `to_number()` | `Number(raw)` (`21.48925`) | `Number(outward string)` (`21.49`) |
| `to_minor()` | rounded half-up | unchanged |
| `amount()` | exact Decimal | unchanged (the escape hatch for full precision) |
| arithmetic, `round`, `convert`, `allocate`, comparisons | — | unchanged |

- Zero-exponent currencies have no decimal point (`"500"`); padding never adds `.`.
- `-0` after rounding (e.g. `-0.004 USD`) renders as `"0.00"` (sign dropped), matching
  `minor_units: 0`.
- `format()`'s `SYMBOL` table is deleted. Format is `<CODE><space><outward string>`; no grouping
  separators (locale-dependent).
- `to_number()` follows S1 because it is an outward form *(design call)*; `amount()` is the only
  full-precision exit.
- The identity key (`__id_key`) and ordering stay on the **exact** amount: `21.48925 USD` and
  `21.49 USD` are different values that print the same. (Equality is about the value, output is
  about presentation.)

### 2. Operator currency config (A)

New optional top-level key in `config.json`:

```json
"currencies": { "add": { "XCG": 2 }, "allow":   ["USD", "EUR", "XCG"] }
"currencies": { "add": { "XCG": 2 }, "disable": ["EUR"] }
```

`allow` (whitelist mode) and `disable` (blacklist mode) are **mutually exclusive**: setting both
refuses to start ("use either `allow` or `disable`, not both"). There is no precedence rule to
learn. `add` combines with either mode and is the only way to introduce a code or change an
exponent.

Effective set, computed once at boot:

1. start from the built-in defaults;
2. apply `add` (adds a code, or overrides a default's exponent);
3. `allow` set → keep only those codes; `disable` set → remove those codes; neither → keep all.

Validation (any failure refuses to start, like other config guards):

- `allow` and `disable` are not both present;
- `allow`, if present, is non-empty (an empty allow-list would disable money entirely);
- in `allow` mode, every `add` code must also appear in `allow` (otherwise the add would be
  silently dropped — a contradiction, so refuse) *(design call)*;

- every code matches `^[A-Z]{3}$` (ISO 4217 alphabetic code syntax, N);
- every exponent is an integer `0..=4` (the range ISO 4217 List One uses);
- a code in `allow` or `disable` must exist in defaults ∪ `add` (catches typos);
- unknown keys inside `currencies` are rejected.
- `default_currency`, if set, must be in the effective set.

At runtime an unknown/removed code throws the existing `unknown currency: XXX` error, at
construction, in `convert(to, …)`, and anywhere else a code is resolved. A per-request
`config.currency` is **not** checked by the handler; an excluded code fails only when money is
actually built with it (same as an unknown code today; keeps zero per-request cost; no new
client-facing error shape) *(design call)*. The boot check of `default_currency` happens after it
is uppercased the same way the money cascade does.

The built-in default table must have **one source** shared by Rust (boot validation) and
`money.js`. Lazy std units are precompiled, request-independent bytecode, so the policy reaches JS
as a global read when the unit evaluates, never spliced into source.

**Plumbing** follows the existing `default_currency` path: `Config` (runlet crate) → server state
and the CLI `run`/`test` boot → invocation → the sandbox. Constraint: a deployment with no
`currencies` key pays nothing extra per request. When configured, the policy crosses into JS as
one global read by `money.js` (shape is the builder's call: delta or resolved map).

### 3. Built-in table refresh (one-time)

Per ISO 4217 Amendment 180 and the 2025 Caribbean guilder change: remove `BGN` and `ANG`, add
`XCG` (exponent 2). This is a one-time correction; correctness no longer depends on the table
staying current.

### 4. Documentation

- `PROJECT.md`: invariants — outward money string rule (S1), currency data ownership
  (defaults + operator config, no locale data in runlet), the `half_up` output convention labeled
  as convention; record that `format()` symbols were deliberately removed and why.
- `README.md`: the `currencies` config, new `format()`/JSON examples, "localized display is your
  frontend's job".
- `config.example.json`: show the `currencies` block.
- `base.d.ts` doc comments for `format`/`toString`/`toJSON`; regenerate `container/types.d.ts`.

## Breaking changes

Allowed (no users yet). `format()` output changes shape; `toString`/JSON amounts are padded and
rounded; `BGN`/`ANG` stop resolving.

## Left to the builder

- Shape of the JS-side policy global; where the effective set is resolved (Rust at boot is
  preferred so JS stays trivial).
- Exact error messages for config validation (follow existing guard wording).
- Test placement (money engine tests compile under `--no-default-features`; config tests in
  `crates/runlet/src/config/tests.rs`).
