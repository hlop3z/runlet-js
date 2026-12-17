# Calendar precision for business scripts: design

**Status:** implemented (PRs #6–#9 + phase 5) · **Date:** 2026-12-16 · **Plan:** `docs/superpowers/plans/2026-12-16-calendar-precision.md`

## Problem

Business scripts deal in due dates, birthdays, contract terms, payment terms ("net 30", "P1M"),
SLA windows and settlement days. The `datetime` value-util is instant-based and strong, but a
review found these gaps. The first two are existing bugs and the rest are missing features:

| # | Gap | Effect today | Kind |
|---|-----|--------------|------|
| G0a | `cmp/eq/lt/lte/gt/gte/is_between/diff/diff_in` turn a **string** operand into `Number(str)` = `NaN` (`js/datetime.js` `msOf`) | `dt.eq("2099-01-01")` returns **true** for any `dt`; every ordering comparison against a string returns "equal". Silent wrong answer | bug |
| G0b | `add_business_days(n)` loops in JS with no input check | `1.5` adds 2 days, `NaN` is a no-op, `1e9` runs until the timeout and makes one FFI call per day | bug |
| G1 | A date with no time is midnight **UTC** | `parse("2026-07-10").in_zone("America/New_York").day()` is **9**, so due dates and birthdays are off by one day for every zone west of UTC | precision |
| G2 | `diff_in` has no `months`/`years`, and `days` means 24 h | Age, tenure and "months overdue" can't be computed; "days" across a DST change is off by one | precision |
| G3 | `add`/`sub` take only `{months: 1}`-style objects | ISO 8601 durations from config (`"P1M"`, `"P30D"`) must be parsed by hand | ergonomics |
| G4 | Business days are hard-coded Sat/Sun with no holidays | Wrong for every real SLA or settlement date, and wrong for Fri/Sat weekends | correctness |
| G5 | There is no currency conversion at a given rate | Authors write `$(m.amount().mul(r), "EUR")` and choose rounding themselves | ergonomics (optional) |

## Scope and non-goals

In scope: G0–G5, as extensions of `$std.datetime` and `$std.money`. **No new `$std` member** and
no new bare global, so the namespace, freeze, lazy-unit table and expose list stay as they are.

Permanent non-goals (from the value-util stability filter):
- **Holiday or weekend data** of any country. Callers supply it, and runlet only computes.
- **FX rates.** Callers supply the rate.
- A `today()` / clock-reading constructor. `now()` stays the only reader of the clock, so the
  deterministic profile needs no new prune.
- Changing `parse("2026-07-10")` → midnight UTC. It stays (it's documented and follows RFC 3339),
  and the new plain-date type is the correct tool for dates.

## Decisions

**D1. A plain-date type: `$std.datetime.date(input) → PlainDate`.**
It follows ISO 8601 calendar dates, Temporal `PlainDate` and SQL `DATE`: a year, month and day
with no time zone. It is immutable and snake_case. The canonical form is the string `"YYYY-MM-DD"`,
over the years 0000–9999 (the same range as datetime). Input can be `YYYY-MM-DD` / `YYYYMMDD`,
`{year, month, day}` or a `PlainDate`. A string carrying a time or offset **throws**, so a date is
never truncated silently. Conversions are always explicit:
- `DateTime.to_date(zone?)` returns the calendar date in `zone`, else the view zone, else UTC.
- `PlainDate.to_datetime(zone?, time?)` returns the instant at `time` (`"HH:mm"` or `"HH:mm:ss"`,
  default `00:00`) in `zone` (default UTC). A DST gap moves forward and a fold resolves to the
  earlier time, as in `datetime` today.

It serializes to `"YYYY-MM-DD"`, and `date(x.iso())` gives back the same value (round trip). The
list/dict hooks are `__order_key` = `__id_key` = the canonical string. Fixed-width four-digit years
make string order the same as chronological order.

**D2. Mixed types are rejected, never coerced.** Comparing or subtracting a `PlainDate` and a
`DateTime` throws. Strings and numbers are parsed with the receiver's own parser, and invalid input
throws. That fixes G0a. In `list`, ordering keys of different JS types (number against string)
throw instead of sorting in an arbitrary order.

**D3. ISO 8601 durations as input.** `add`/`sub` on both types accept a duration string as well as
the delta object. It is parsed by jiff's Temporal ISO 8601 span parser (rented, not built):
`P[nY][nM][nW][nD][T[nH][nM][n[.f]S]]`, with an optional leading `-`. Rules:
- A fraction is allowed only on the smallest *clock* unit, as Temporal allows.
- A fractional calendar unit, an empty `P`/`PT`, anything finer than milliseconds, or the
  "friendly" format (`"1 month"`) **throws**.
- On a `PlainDate`, any clock unit throws.

The calendar/clock rules are the ones `add` already has: months clamp to the end of the month,
calendar units keep wall-clock time in the view zone, and clock units are exact.

**D4. Calendar difference: `diff_span(other, largest_unit?) → Span`** on both types. `Span` is
`this − other`, with the same sign convention as `diff`. It is computed by jiff `until` on the
receiver's calendar (the view zone for a `DateTime`). The fields are `{sign, years, months, weeks,
days, hours, minutes, seconds, ms, iso}`. Every field carries the sign, and `iso` is the ISO 8601
duration (`"P1Y2M5D"`, `"-P3D"`, `"PT0S"`). The default `largest_unit` is `"days"`. A `PlainDate`
accepts only `years|months|weeks|days`. **Invariant:** `other.add(this.diff_span(other, u).iso)`
equals `this`, checked by a property test.

`diff_in` gains `"months"` and `"years"`, which return that component of `diff_span(other, unit)`.
The meaning of `days` is unchanged (24-hour units) and is now documented, with `PlainDate` as the
tool for calendar days.

**D5. Business calendar given by the caller.** On both types:
- `add_business_days(n, cal?)`
- `is_business_day(cal?)`
- `business_days_between(other, cal?)`

Here `cal = {weekend?: number[], holidays?: Array<string|PlainDate>}`. `weekend` holds ISO weekdays
1–7 and defaults to `[6, 7]`. The calculation runs in Rust with one FFI call. Rules:
- `n` must be an integer with `|n| ≤ 100000`.
- `weekend` must be 0–6 distinct values in 1–7. Seven days throws.
- `holidays` may hold at most 10000 entries, each parsed as a `PlainDate`.
- `add_business_days(0)` returns the receiver unchanged.
- `business_days_between` counts the half-open range `[min, max)`, as numpy `busday_count` does.
  The count is negative when `other < this`.

On a `DateTime` the calendar date is taken in the view zone and the wall-clock time is kept. Calls
with no arguments behave exactly as today.

**D6. `Money.convert(to, rate, mode?)`** returns `round(amount × rate)` in `to`, rounded to the
minor unit of `to` with `mode` (default `half_up`). The rate means **1 unit of this currency =
`rate` units of `to`**. It must be greater than 0. Converting to the same currency throws, because
it is almost always a bug. An unknown `to` throws through the existing currency check.

## Failure modes, risks and safeguards

The goal is that no single component can fail silently or bring down a request. Each row names how
a failure would show up, and the guard that turns it into a loud, catchable error or prevents it.

| # | Failure point | Risk | Safeguard | Proven by |
|---|---------------|------|-----------|-----------|
| R1 | JS wrapper and Rust disagree on calendar rules (two places doing math) | drift, inconsistent answers | **All calendar math in Rust (jiff)**. JS only marshals and validates types. The existing JS business-day loop moves to Rust | the FFI is the only path; tests run through `run_script` end to end |
| R2 | A jiff upgrade changes semantics (end-of-month, DST, `until`) | silent behaviour change in production | golden-value tests pin each documented rule; property tests pin the round-trip invariants; `cargo vet` review is required for any jiff bump | Tasks 4, 7, 8 tests |
| R3 | Unbounded work from untrusted input (`n=1e9`, a huge holiday list, a 7-day weekend) | CPU exhaustion, timeouts, one tenant starving the pool | hard caps (`|n| ≤ 100000`, ≤ 10000 holidays, weekend ≤ 6 days); work in O(n + h) and O(span/7 + h) in Rust; the existing timeout and op caps stay as a backstop | Task 9 cap tests |
| R4 | Silent precision loss (truncated time, fractional days, sub-ms durations, non-integer `n`) | wrong totals, invisible to the author | every lossy input **throws** with a message naming the rule; nothing rounds silently except `convert`'s documented rounding mode | Tasks 1, 5, 7 negative tests |
| R5 | Ambiguous calendar facts (DST gap/fold, Feb 29 anniversaries, Jan 31 + 1 month) | different expectations by jurisdiction | one documented rule each (gap → forward, fold → earlier, clamp end of month, jiff/Temporal for `until`), listed in `docs/10-datetime.md` | Tasks 5, 8 pinned cases |
| R6 | Type confusion (date compared with datetime, number vs string sort keys, string operands as NaN) | silent wrong answers (G0a happens today) | D2: explicit rejection; strings parsed, never put through `Number()` | Tasks 1, 5, 6 |
| R7 | Output that doesn't parse back | data corruption across a JSON boundary | every new output (`PlainDate.iso/toJSON`, `Span.iso`, durations) parses back to the same value | property tests, Tasks 5, 8 |
| R8 | A panic in the shared `__sys` bridge | one bad input aborts the request or worse | Rust code returns `Result` everywhere; workspace restriction lints (no indexing/unwrap) apply; the duration and date parsers get property/fuzz-style random-input tests that must return `Err`, never panic | Tasks 4, 7 |
| R9 | `sys.rs` keeps growing (1215 lines) and becomes the module everyone edits | merge conflicts, risky reviews | split into `sys/` submodules first, moving code only, guarded by the existing test suite | Task 3 |
| R10 | Typings drift from runtime | IntelliSense lies; a golden test fails late | every task that adds API updates `base.d.ts` in the same commit; existing typings tests run in the gates | each task |
| R11 | Per-request bootstrap cost grows | throughput regression (ceiling is accepted, not to be lowered) | new code lives in the existing lazy `datetime` unit and is built only when touched; no new eager work; the `surface_bytecode` tests stay green | gates |
| R12 | The deterministic profile gains an ambient-authority leak | non-reproducible runs | no new API reads the clock or randomness; the deterministic test asserts that only `now` is pruned and that the new methods exist | Task 5 |
| R13 | Rollout breaks existing scripts | regressions | phased PRs, each merged only after green CI. The behaviour changes for existing calls are only: string operands now compare correctly, invalid ones throw, bad `n` throws. Nobody runs runlet yet, so no migration path is needed | PR boundaries |

## Rollout

Five PRs, each shippable on its own and merged only after green CI:
1. Fixes and refactor (G0a, G0b, `sys/` split)
2. `PlainDate` (G1)
3. Durations and calendar diff (G2, G3)
4. Business calendars (G4)
5. `Money.convert` (G5, optional)
