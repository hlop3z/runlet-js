# Hardening + cleanups — design (short)

Date: 2026-12-17. Batch of four independent items from the post-money-boundary handoff, shipped as
three PRs in order A → B → C. No users yet, so breaking removals need no migration path.

## Intent

Close real holes and inconsistencies left after the calendar-precision and money-boundary work:
the sandbox's guarantees (deterministic profile, operator currency policy) must hold no matter what
a script does in JS; identity must agree with equality; and the date surface must follow the
"standards, no volatile data" rule.

Anti-goal: chasing every JS-level tamper path. A script that poisons its own intrinsics only
corrupts its own output; we care about guarantees the **operator** relies on.

## A — Enforce guarantees at the native boundary (#2)

Finding (from reading code): the native bridges `__sys` / `__decimal` are plain globals callable by
user code. Under `Profile::Deterministic`, `now` and `uuid` are pruned only from the JS wrappers, so
`__sys("datetime","now","{}")` and `__sys("crypto","uuid","{}")` still return ambient values.
Money's currency check uses `Object.prototype.hasOwnProperty.call(TABLE, cur)`, which a script can
override before the first `$` use to make an unknown/disabled currency resolve.

Approaches considered:
1. **Native enforcement (chosen).** The Rust side of the bridge refuses ambient ops under the
   deterministic profile; the currency table is resolved natively and checked in a way user code
   cannot redirect. Holds regardless of JS tampering.
2. JS-side hiding (capture bridges in closures, delete the globals, pin `globalThis`). Rejected as
   the primary fix: whack-a-mole, and every lazy build runs in the user's realm after user code.

Design:
- `__sys` native dispatch knows the profile; under `Deterministic`, `datetime.now` and `crypto.uuid`
  return an error ("not available in the deterministic profile"). JS prunes stay (surface shape).
- The effective currency table (operator table or ISO 4217 defaults) is injected natively, before
  user code, as ONE frozen **null-prototype** object on the existing non-writable,
  non-configurable `__currency_table` slot (never `null` any more). `money.js` drops its
  `ISO4217_DEFAULTS` fallback and checks membership with the `in` operator (not overridable, and
  a null prototype means `Object.prototype` pollution cannot add codes).
- Deleting the bridge globals is NOT done: with native enforcement, direct bridge calls grant
  nothing beyond the wrapped API (secrets are resolved by name in Rust and only usable as HMAC keys).
- Tests: tamper tests that call `__sys` directly under Deterministic, and that override
  `Object.prototype.hasOwnProperty` / add `Object.prototype.ZZZ` before the first `$`.

## B — Scale-normalized identity keys (#1)

`$("5")` and `$("5.00")` (and `decimal("5")` vs `decimal("5.00")`) compare equal but dedupe/group
apart. Fix: `__id_key` uses the canonical scale-free form — trailing fractional zeros stripped,
`-0` → `0`. Money keeps the currency in the key (`"5 USD"`). Equality, ordering, and the visible
value (`toString`/`toJSON`) are unchanged; only grouping/dedup identity changes. Builder's call:
normalize in JS over the canonical decimal string vs. a native `normalize` op.

## C — Date surface + docs (#4, #5)

- **Remove `DateTime.is_weekend()`** (mirrors the earlier `PlainDate.is_weekend` drop). Update
  `base.d.ts` and README, and record it in PROJECT.md's deliberately-removed list with the reason
  below so it is not re-added.

  **Why it goes (proposed by Claude, approved 2026-12-17):** `is_weekend()` takes no arguments and
  hardcodes Saturday/Sunday, so it silently gives one region's answer as if it were a fact. The
  weekend is regional — CLDR weekData lists Fri/Sat (e.g. much of the Middle East), Sunday-only and
  other patterns — and that table changes over time, so baking it in would break the "no volatile
  data in the binary" rule, while hardcoding Sat/Sun is wrong for many operators. The
  business-calendar methods already answer the question correctly: `is_business_day(cal)` with
  `cal.weekend` lets the caller say what their weekend is. Their Sat/Sun *default* is acceptable
  where `is_weekend()` is not, because it sits on a call that takes the calendar and is overridden in
  that same call; `is_weekend()` had no such slot. Weekday facts stay: `weekday()` (ISO 1=Mon…7=Sun)
  lets a script write its own weekend test in one line.
- **Accept ISO 8601 week dates and ordinal dates** in date parsing: `YYYY-Www-D` and `YYYY-DDD`
  (extended form; basic form `YYYYWwwD` / `YYYYDDD` is builder's call). Invalid week/day numbers
  throw. Output format is unchanged (calendar date).
- **Spec fix:** the money-boundary spec's `"disable": ["BGN"]` example → a currency still in the
  defaults.
- **Document** in PROJECT.md (and README where identity is explained) that PlainDate identity =
  its canonical ISO string, by design (ISO 8601 + Temporal).

## Left to the builder

Exact error strings, test file placement, whether week/ordinal parsing lives in the Rust parse
path (preferred) or a JS pre-pass, and whether the profile reaches `__sys` via its config struct or
a separate flag.
