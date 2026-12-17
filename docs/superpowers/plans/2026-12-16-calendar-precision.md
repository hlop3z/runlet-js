# Calendar precision Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix the two silent datetime bugs, then add a plain-date type, ISO 8601 duration input, calendar differences, caller-supplied business calendars and `Money.convert`, each with explicit failure safeguards.

**Architecture:** All calendar math lives in Rust (jiff) behind the existing `__sys(domain, op, json)` bridge, split into focused `sys/` submodules. `js/datetime.js` and `js/money.js` stay thin wrappers that only marshal and type-check. New API hangs off `$std.datetime` and `Money`, so there is no new `$std` member.

**Tech Stack:** Rust 2024 (1.92), rquickjs 0.12, jiff 1.1 (`tzdb-bundle-always`), serde_json, pure ES5-style JS wrappers.

**Spec:** `docs/superpowers/specs/2026-12-16-calendar-precision-design.md` (decisions D1–D6, risks R1–R13).

## Global Constraints

- No new crates. jiff's existing features cover span parsing and `until`.
- No holiday, weekend or FX data in the repo, ever.
- No new clock or randomness reads; `now()` stays the only one.
- Every new method works under both `Full` and `Deterministic` profiles.
- snake_case only.
- Every lossy or invalid input throws an `Error` whose message starts with the method name (e.g. `"date: …"`, `"add: …"`, `"add_business_days: …"`, `"convert: …"`). Never round or truncate silently.
- Every new string output parses back to the same value.
- Rust: no panics. Return `Result<_, String>` and use checked math. Lib code obeys the workspace restriction lints (no indexing/slicing/unwrap; `#[expect(..., reason = …)]` over `allow`). Test code is exempt.
- Module split: a module with a submodule is a `mod.rs` directory; no wildcard imports; `cfg(test)`-gate test-only re-exports.
- Caps: `MAX_BUSINESS_DAYS = 100_000`, `MAX_HOLIDAYS = 10_000`, weekend ≤ 6 distinct ISO weekdays in 1–7.
- `base.d.ts` changes in the same commit as the API it describes.
- Build and test only inside the Docker build container (WDAC blocks native cargo), driven from PowerShell: `docker exec runlet_build sh -c 'cd /work && cargo …'`.
- Gates after the last edit of each task: `cargo fmt --all --check` (trust the printed diff, not the exit code), `cargo clippy --workspace` (plain, not `--all-targets`), `cargo test --workspace`, `cargo test -p runlet-core --no-default-features`.
- One PR per phase: Phase 1 = Tasks 1–3, Phase 2 = Tasks 4–6, Phase 3 = Tasks 7–8, Phase 4 = Task 9, Phase 5 = Task 10. Merge each after green CI and sync `main` before starting the next.

## Review Focus

In test snippets, `date(…)` is shorthand for `$std.datetime.date(…)` and `parse(…)` for `$std.datetime.parse(…)`.

1. **Feb 29 anniversaries.** `date('2027-02-28').diff_in('2024-02-29', 'years')`: people expect a single documented answer. Pin whatever jiff gives (Temporal-conformant), and write that rule in `docs/10-datetime.md` (Task 8).
2. **Business-day start on a non-business day.** `date('2026-07-11')` (a Saturday) `.add_business_days(1)` must be Monday `2026-07-13`, and `.add_business_days(0)` must stay Saturday (Task 9).
3. **Zoned `DateTime` at the date line.** `parse('2026-07-10T02:00:00Z').in_zone('America/New_York').to_date().iso()` must be `"2026-07-09"`; this is the G1 bug class (Task 5).
4. **Holidays that fall on the weekend.** A holiday on a Saturday must not consume an extra business day (Task 9).
5. **Mixed list contents.** `$std.list([date('2026-01-02'), parse('2026-01-01T00:00:00Z')]).sort_by()` must throw, not order arbitrarily (Task 6).

---

## Phase 1: fixes and refactor

### Task 1: Datetime operands are parsed, never coerced with `Number()`

**Files:**
- Modify: `crates/runlet-core/src/js/datetime.js` (`msOf`, around line 38)
- Test: `crates/runlet-core/src/engine/datetime_tests.rs`

**Interfaces:**
- Produces: `msOf(other) -> number` (internal). Accepts a `DateTime` (its `ms`), a finite integer number, or a string (`parse(other).ms`). Anything else throws `Error("datetime: expected a datetime, epoch ms or date string")`. Task 5 extends it to reject `PlainDate`.

- [ ] **Step 1: Write the failing test** `string_operands_compare_correctly`

```rust
let out = run_script("function handler() { \
   const d = $std.datetime.parse('2026-07-10T00:00:00Z'); \
   return json({ eqFar: d.eq('2099-01-01'), lt: d.lt('2099-01-01'), \
     eqSame: d.eq('2026-07-10T00:00:00Z'), between: d.is_between('2026-07-01', '2026-07-31'), \
     diff: d.diff('2026-07-08T00:00:00Z').days, diffIn: d.diff_in('2026-07-08', 'days') }); }");
assert!(out.contains("\"eqFar\":false") && out.contains("\"lt\":true"), "{out}");
assert!(out.contains("\"eqSame\":true") && out.contains("\"between\":true"), "{out}");
assert!(out.contains("\"diff\":2") && out.contains("\"diffIn\":2"), "{out}");
```

- [ ] **Step 2: Write the failing test** `invalid_operands_throw`. For each of `d.eq('not a date')`, `d.lt(NaN)`, `d.cmp({})`, `d.diff(1.5)`, assert the output starts with `ERROR` (or the handler catches the error and returns its message, which must contain `"datetime: expected"` for the last three).

- [ ] **Step 3: Run the tests and see them fail**

Run: `docker exec runlet_build sh -c 'cd /work && cargo test -p runlet-core string_operands_compare_correctly invalid_operands_throw'`
Expected: FAIL (`eqFar` is `true`).

- [ ] **Step 4: Implement `msOf` as specified in Interfaces.** The number branch requires `Number.isInteger(x)`.

- [ ] **Step 5: Run the tests and see them pass.** Then run the full gates.

- [ ] **Step 6: Commit** `fix(datetime): parse string operands instead of coercing to NaN`

### Task 2: `add_business_days` validates `n`

**Files:**
- Modify: `crates/runlet-core/src/js/datetime.js` (`add_business_days`, around line 112)
- Test: `crates/runlet-core/src/engine/datetime_tests.rs`

**Interfaces:**
- Produces: the JS constant `MAX_BUSINESS_DAYS = 100000`, which must equal the Rust constant from Task 9.

- [ ] **Step 1: Write the failing test** `add_business_days_rejects_bad_n`. Each of `1.5`, `NaN`, `'2'`, `100001` and `-100001` throws a message containing `"add_business_days: n must be an integer"` or `"add_business_days: |n| exceeds 100000"`. `fri.add_business_days(100000)` succeeds.
- [ ] **Step 2: Run it and see it fail** (`1.5` returns a value today).
- [ ] **Step 3: Add the guard** at the top of `add_business_days`: `Number.isInteger(n)` and `Math.abs(n) <= MAX_BUSINESS_DAYS`.
- [ ] **Step 4: Run it and see it pass, then run the gates.**
- [ ] **Step 5: Commit** `fix(datetime): validate add_business_days n (integer, bounded)`

### Task 3: Split `sys.rs` into `sys/` submodules (move only)

**Files:**
- Move: `crates/runlet-core/src/sys.rs` → `crates/runlet-core/src/sys/mod.rs` (crypto, encoding, dispatch, context stay here)
- Create: `crates/runlet-core/src/sys/datetime.rs`. Move in every `datetime_*` function, `parse_*`, `canonical_*`, `profile_patterns`, the zone helpers, `utc_civil`, `civil_ms`, `local_at`, `offset_at`, `from_local`, `split_duration`, `divmod`, the datetime constants, and `mod datetime_profile_tests`.

**Interfaces:**
- Produces: `pub(super) fn datetime_dispatch(op: &str, payload: &Value) -> Result<Value, String>` in `sys/datetime.rs`; `sys/mod.rs` keeps calling it from `dispatch`. Shared helpers `field_str`/`field_i64` become `pub(super)` in `sys/mod.rs`.

- [ ] **Step 1: Move the code.** No logic edits; only paths and visibility change.
- [ ] **Step 2: Run the gates.** Expected: the same test count passes as on `main`. Compare the `cargo test` summary lines before and after.
- [ ] **Step 3: Commit** `refactor(sys): move datetime domain into sys/datetime.rs`. Then open the Phase 1 PR, merge after green CI and sync `main`.

## Phase 2: `PlainDate`

### Task 4: Rust `date` domain

**Files:**
- Create: `crates/runlet-core/src/sys/date.rs`
- Modify: `crates/runlet-core/src/sys/mod.rs` (`dispatch`: add the arm `"date" => date::date_dispatch(op, &parsed)`)
- Test: `#[cfg(test)] mod tests` in `sys/date.rs`

**Interfaces:**
- Produces: `pub(super) fn date_dispatch(op: &str, payload: &Value) -> Result<Value, String>` with these ops. `d` is always a canonical `"YYYY-MM-DD"` string:
  - `parse {input: string|{year,month,day}}` → `"YYYY-MM-DD"`. Accepts `YYYY-MM-DD` or `YYYYMMDD` only. Anything with `T`, a time or an offset → `Err("date: expected a calendar date (YYYY-MM-DD), got a date-time")`.
  - `parts {d}` → `{year, month, day, weekday, quarter, day_of_year, iso_week:{week, week_year}, days_in_month}`
  - `add {d, months, days}` → `d`. Years and weeks are folded in by JS; months clamp to the end of the month.
  - `start_of {d, unit}` / `end_of {d, unit}` with `unit ∈ week|month|quarter|year` → `d`
  - `format {d, pattern}` → string. Tokens `YYYY YY MM DD`; `HH`, `mm`, `ss` or `SSS` → `Err("format: a date has no time tokens")`
  - `of_instant {ms, zone?}` → `d` (the local calendar date of the instant)
  - `to_instant {d, zone?, time?}` → ms. `time` is `"HH:mm"` or `"HH:mm:ss"`, default `"00:00"`. A gap moves forward and a fold takes the earlier time (reuse `from_local` from `sys/datetime.rs`, made `pub(super)`).
- Consumes: `sys::datetime::{from_local, parse_zone, resolve_zone, utc_civil, civil_ms}` (`pub(super)`).
- Reuse the existing `boundary_date`/`week_boundary`/`quarter_boundary` from `sys/datetime.rs` rather than duplicating them.

- [ ] **Step 1: Write the failing Rust tests**
  - `parse_canonicalizes`: `"20260710"` and `{year:2026,month:7,day:10}` → `"2026-07-10"`
  - `parse_rejects_time`: `"2026-07-10T00:00:00Z"` gives the `Err` above
  - `parse_rejects_invalid`: `"2026-02-30"`, `"2026-7-1"` → `Err`
  - `add_clamps`: `add {d:"2024-01-31", months:1, days:0}` → `"2024-02-29"`
  - `range_edges`: `add {d:"9999-12-31", months:0, days:1}` → `Err`; `add {d:"0000-01-01", months:0, days:-1}` → `Err`
  - `of_instant_zone`: `{ms: <2026-07-10T02:00Z>, zone:"America/New_York"}` → `"2026-07-09"`
  - `to_instant_gap`: `{d:"2026-03-08", zone:"America/New_York", time:"02:30"}` → the ms of `2026-03-08T07:30:00Z`
  - `random_input_never_panics`: 10 000 random ASCII strings (reuse the profile tests' seeded generator) through `parse` all return `Ok` or `Err`
  - `round_trip`: for 2 000 seeded random days in range, `parse(d)` == `d`
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement `date_dispatch`** over `jiff::civil::Date`.
- [ ] **Step 4: Run them and see them pass, then run the gates.**
- [ ] **Step 5: Commit** `feat(date): Rust calendar-date domain`

### Task 5: `PlainDate` JS wrapper, conversions and typings

**Files:**
- Modify: `crates/runlet-core/src/js/datetime.js`
- Modify: `crates/runlet-core/src/js/base.d.ts` (new `PlainDate`, `PlainDateInput`, `PlainDateUnit`; `DateTimeFactory.date`; `DateTime.to_date`)
- Modify: `docs/10-datetime.md` (new section "Dates without a time"; a warning box in "What `parse` accepts" pointing date-only users to `date()`)
- Test: `crates/runlet-core/src/engine/datetime_tests.rs`

**Interfaces:**
- Consumes: the Task 4 ops, and `msOf` from Task 1.
- Produces (used by Tasks 7–9):
  - `$std.datetime.date(input: string | {year,month,day} | PlainDate): PlainDate`
  - `PlainDate`: `year() month() day() weekday() quarter() day_of_year() iso_week() days_in_month()`, `add(delta)` / `sub(delta)` (delta keys `years|months|weeks|days`; any clock key throws `"add: a date has no time units"`), `start_of(unit)` / `end_of(unit)`, `cmp eq lt lte gt gte is_between` (operand: a `PlainDate` or a date string), `to_datetime(zone?: string, time?: string): DateTime`, `iso(): string`, `format(pattern)`, `toJSON()` / `toString()` → `iso()`, `__order_key()` / `__id_key()` → `iso()`
  - `DateTime.prototype.to_date(zone?: string): PlainDate`
  - Internal: `dateOf(x) -> string`, which parses an operand to canonical `d`; a `DateTime` operand throws `"cannot compare a date with a datetime"`. `msOf` gains the mirror case: a `PlainDate` throws `"cannot compare a datetime with a date"`.
  - `PlainDate` instances are immutable like `DateTime` (same freeze or defineProperty pattern).

- [ ] **Step 1: Write the failing test** `plain_date_basics`. Assert each value:
  - `date('2026-07-10').weekday()` → `5`
  - `date('2024-01-31').add({months:1}).iso()` → `"2024-02-29"`
  - `json({d: date('2026-07-10')})` contains `"d":"2026-07-10"`
  - `date('2026-07-10').format('DD/MM/YYYY')` → `"10/07/2026"`
  - `date('2026-07-10').lt('2026-07-11')` → `true`
  - `date(date('2026-07-10').iso()).eq(date('2026-07-10'))` → `true`
- [ ] **Step 2: Write the failing test** `plain_date_conversions`:
  - `parse('2026-07-10T02:00:00Z').in_zone('America/New_York').to_date().iso()` → `"2026-07-09"` (Review Focus 3)
  - `parse('2026-07-10T02:00:00Z').to_date().iso()` → `"2026-07-10"`
  - `date('2026-07-10').to_datetime('Asia/Tokyo').iso()` → `"2026-07-10T00:00:00+09:00[Asia/Tokyo]"`
  - `date('2026-03-08').to_datetime('America/New_York', '02:30').iso()` → `"2026-03-08T03:30:00-04:00[America/New_York]"`
- [ ] **Step 3: Write the failing test** `plain_date_rejections`. Each of these throws with the message shown:
  - `date('2026-07-10T00:00:00Z')` → `"date: expected a calendar date"`
  - `date('2026-07-10').add({hours:1})` → `"add: a date has no time units"`
  - `date('2026-07-10').eq(parse('2026-07-10'))` → `"cannot compare a date with a datetime"`
  - `parse('2026-07-10').eq(date('2026-07-10'))` → `"cannot compare a datetime with a date"`
  - `date('2026-07-10').format('HH')` → `"format: a date has no time tokens"`
- [ ] **Step 4: Extend** `deterministic_profile_removes_only_now` to assert that `$std.datetime.date` and `DateTime.prototype.to_date` exist under `Deterministic` (R12).
- [ ] **Step 5: Run the tests and see them fail.**
- [ ] **Step 6: Implement the wrapper and the typings, and write the doc section.** The doc must state the rule "a date is a calendar day, a datetime is an instant; convert explicitly".
- [ ] **Step 7: Run the tests and see them pass, then run the gates** (the typings tests in `std_namespace_tests.rs` included).
- [ ] **Step 8: Commit** `feat(datetime): PlainDate via $std.datetime.date with explicit conversions`

### Task 6: `list` refuses to order keys of mixed types

**Files:**
- Modify: `crates/runlet-core/src/js/list.js` (`cmp_order`, around line 74; used by `sort_by` and every ordering verb)
- Modify: `docs/13-lists-and-dicts.md` (one line under sorting)
- Test: the `#[cfg(test)]` list tests in `crates/runlet-core/src/collections.rs`

**Interfaces:**
- Produces: `cmp_order(a, b)` throws `Error("sort: cannot order values of different types")` when the two order keys are both non-null and `typeof` differs, and neither is a Decimal pair. The null/undefined ordering stays as it is today.

- [ ] **Step 1: Write the failing test** `sort_rejects_mixed_types`:
  - `$std.list([date('2026-01-02'), $std.datetime.parse('2026-01-01T00:00:00Z')]).sort_by()` throws with the message above (Review Focus 5)
  - `$std.list([2, 'a']).sort_by()` throws
  - `$std.list([date('2026-01-02'), date('2026-01-01')]).sort_by()` gives the dates in order
- [ ] **Step 2: Run it and see it fail.**
- [ ] **Step 3: Implement the guard.**
- [ ] **Step 4: Run it and see it pass, then run the gates.** No existing list test may change its expectation. If one does, stop and report: that is a behaviour change outside the spec.
- [ ] **Step 5: Commit** `fix(list): refuse to order mixed-type keys`. Then open the Phase 2 PR, merge after green CI and sync `main`.

## Phase 3: durations and calendar difference

### Task 7: ISO 8601 duration strings in `add` / `sub`

**Files:**
- Create: `crates/runlet-core/src/sys/duration.rs`
- Modify: `crates/runlet-core/src/sys/mod.rs` (`dispatch`: the arm `"duration" => duration::duration_dispatch(op, &parsed)`)
- Modify: `crates/runlet-core/src/js/datetime.js` (`shifted` and the `PlainDate` `add`/`sub` accept a string)
- Modify: `base.d.ts` (`add(delta: DateTimeDelta | string)`, and the same for `PlainDate`); `docs/10-datetime.md` (a "Durations" subsection with the grammar and the rejection list)
- Test: `sys/duration.rs` unit tests; `datetime_tests.rs`

**Interfaces:**
- Produces: `duration_dispatch("parse", {text}) -> {months: i64, days: i64, fixed_ms: i64}`, with years folded into months and weeks into days. This matches the existing `add` payload, so JS sends the result straight into `call("add", …)`, multiplied by `sign` for `sub`.
- Parse with `jiff::fmt::temporal::SpanParser` (ISO 8601 only, never the friendly format). Then reject spans whose sub-millisecond remainder is non-zero: `Err("add: duration finer than milliseconds")`. Empty `P`/`PT`, a fractional calendar unit and non-ISO text → `Err("add: invalid ISO 8601 duration …")`.
- In JS, a `PlainDate` receiving a non-zero `fixed_ms` throws `"add: a date has no time units"`.

- [ ] **Step 1: Write the failing Rust tests:**
  - `"P1Y2M3W4DT5H6M7.5S"` → `{months:14, days:25, fixed_ms:18367500}`
  - `"-P1D"` → `{months:0, days:-1, fixed_ms:0}`
  - `"PT0.5S"` → `fixed_ms:500`
  - each of `"P"`, `"PT"`, `"P1.5D"`, `"PT0.0001S"`, `"1 month"`, `"P1M "` → `Err`
  - `random_input_never_panics` with 10 000 seeded random strings
- [ ] **Step 2: Write the failing JS test** `add_accepts_iso_durations`:
  - `parse('2026-01-31T00:00:00Z').add('P1M').iso()` → `"2026-02-28T00:00:00Z"`
  - `.sub('-P1D')` equals `.add({days:1})`
  - `date('2026-07-10').add('P1W').iso()` → `"2026-07-17"`
  - `date('2026-07-10').add('PT1H')` throws `"add: a date has no time units"`
- [ ] **Step 3: Run the tests and see them fail.**
- [ ] **Step 4: Implement the duration parser and the JS branch** (`typeof delta === "string"` → `call("duration"…)` → the existing `add` op).
- [ ] **Step 5: Run the tests and see them pass, then run the gates.**
- [ ] **Step 6: Commit** `feat(datetime): accept ISO 8601 duration strings in add/sub`

### Task 8: `diff_span`, and `diff_in` months/years

**Files:**
- Modify: `crates/runlet-core/src/sys/datetime.rs` (new op `diff_span`) and `sys/date.rs` (new op `diff_span`)
- Modify: `crates/runlet-core/src/js/datetime.js`; `base.d.ts` (new `interface Span`, `type SpanUnit = "years"|"months"|"weeks"|"days"|"hours"|"minutes"|"seconds"|"ms"`, `DateTimeDiffUnit` gains `"months"|"years"`); `docs/10-datetime.md` (the "How far apart?" section: `diff_span`, age example, the Feb 29 rule, `days` = 24 h vs `PlainDate` calendar days)
- Test: `datetime_tests.rs`; a property test in `sys/datetime.rs` tests

**Interfaces:**
- Produces:
  - Rust op `datetime.diff_span {a, b, zone?, largest}` and `date.diff_span {a, b, largest}`. Both return `{sign, years, months, weeks, days, hours, minutes, seconds, ms, iso}` for `a − b`, computed with jiff `until` on the calendar of `zone`, with `largest` as the largest unit and ms as the smallest. Every field carries `sign`. `iso` is the ISO 8601 duration: `"PT0S"` for zero, a leading `-` when negative, and fractional seconds for ms (`"PT1.5S"`). `largest` must be one of `SpanUnit`. A `PlainDate` allows only `years|months|weeks|days`; others → `Err("diff_span: unknown unit …")`.
  - JS `DateTime.diff_span(other, largest_unit = "days"): Span` and `PlainDate.diff_span(other, largest_unit = "days"): Span`.
  - JS `diff_in(other, "months"|"years")` returns `diff_span(other, unit)[unit]`. `PlainDate.diff_in(other, unit)` with `unit ∈ days|weeks|months|years`.

- [ ] **Step 1: Write the failing test** `diff_span_calendar`:
  - `parse('2027-03-20T00:00:00Z').diff_span('2026-01-15T00:00:00Z', 'years')` has `years:1, months:2, days:5, iso:"P1Y2M5D", sign:1`
  - the reverse has `years:-1, iso:"-P1Y2M5D", sign:-1`
  - `parse('2026-07-10T13:00:00Z').diff_span('2026-07-08T00:00:00Z').iso` → `"P2DT13H"`
  - age: `date('2026-07-09').diff_in('1990-07-10', 'years')` → `35`, `date('2026-07-10').diff_in('1990-07-10', 'years')` → `36`
  - DST: `parse('2026-03-09T00:00:00-04:00').in_zone('America/New_York').diff_span('2026-03-08T00:00:00-05:00', 'days').iso` → `"P1D"` (a 23-hour calendar day)
- [ ] **Step 2: Write the test** `feb29_anniversary_rule`. Run `date('2027-02-28').diff_in('2024-02-29', 'years')`, record jiff's result as the expected value, and write that rule into the docs (Review Focus 1). The test pins it, so a jiff upgrade that changes it fails loudly (R2).
- [ ] **Step 3: Write the property test** `diff_span_round_trips`. Over 2 000 seeded pairs × the 16-zone `ZONES` list × `largest ∈ {years, months, days, hours}`, `add(b, diff_span(a, b).iso)` == `a` through the dispatch functions (R7). Do the same for `date` pairs.
- [ ] **Step 4: Run the tests and see them fail.**
- [ ] **Step 5: Implement both ops and the JS methods.**
- [ ] **Step 6: Run the tests and see them pass, then run the gates.** If the round-trip property fails for an end-of-month case, stop and report the counterexample. Do not weaken the property.
- [ ] **Step 7: Commit** `feat(datetime): diff_span with ISO 8601 output; diff_in months/years`. Then open the Phase 3 PR, merge after green CI and sync `main`.

## Phase 4: business calendars

### Task 9: Caller-supplied weekend and holidays, computed in Rust

**Files:**
- Create: `crates/runlet-core/src/sys/business.rs`
- Modify: `sys/mod.rs` (`dispatch`: the arm `"business" => business::business_dispatch(op, &parsed)`)
- Modify: `crates/runlet-core/src/js/datetime.js` (replace the JS loop; add the methods to both types); `base.d.ts` (new `interface BusinessCalendar { weekend?: number[]; holidays?: Array<string | PlainDate> }`); `docs/10-datetime.md` ("Business days": rewrite with holidays, a Fri/Sat example, the half-open rule and the caps)
- Test: `sys/business.rs` unit tests; `datetime_tests.rs` (the existing `business_day_helpers` must pass unchanged)

**Interfaces:**
- Produces:
  - Rust `pub const MAX_BUSINESS_DAYS: i64 = 100_000; pub const MAX_HOLIDAYS: usize = 10_000;`
  - `business_dispatch` ops, all over canonical `d` strings:
    - `add {d, n, weekend, holidays}` → `d`
    - `is {d, weekend, holidays}` → bool
    - `count {a, b, weekend, holidays}` → i64, the number of business days in `[min(a,b), max(a,b))`, negative if `b < a`
  - Validation errors:
    - `"add_business_days: n must be an integer"`
    - `"add_business_days: |n| exceeds 100000"`
    - `"business calendar: weekend must be distinct ISO weekdays 1-7"`
    - `"business calendar: weekend cannot be all 7 days"`
    - `"business calendar: more than 10000 holidays"`
    - a holiday that fails `date` parsing → that parser's error, prefixed `"business calendar: "`
  - JS, on both `PlainDate` and `DateTime`:
    - `add_business_days(n, cal?)`
    - `is_business_day(cal?)`
    - `business_days_between(other, cal?): number`
    - `DateTime` maps through `to_date()` in its view zone, then adds the day delta with `add({days})` so the wall-clock time is kept.
    - `is_weekend()` stays Sat/Sun only (it is about the weekend, not a calendar). `cal` defaults to `{weekend:[6,7], holidays:[]}`.
- Algorithm (not determined by the signatures):
  - Build a sorted, deduped `Vec<Date>` of holidays, and a `[bool; 7]` weekend mask.
  - `add`: step one day at a time, counting days that are not weekend and not holidays (binary search). This is bounded by `|n|` ≤ 100 000 plus the weekend/holiday days skipped, and is O(n log h).
  - `count`: `full_weeks × business_per_week`, plus a day-by-day remainder of < 7 days, minus the holidays in `[min, max)` that fall on non-weekend days. This is O(log h + 7) and never iterates the whole span (R3).

- [ ] **Step 1: Write the failing Rust tests:**
  - `add {d:"2026-07-10", n:1}` → `"2026-07-13"`
  - with `holidays:["2026-07-13"]` → `"2026-07-14"`
  - `weekend:[5,6]`, `add {d:"2026-07-09", n:1}` → `"2026-07-12"`
  - Saturday `"2026-07-11"`: `n:1` → `"2026-07-13"`, `n:0` → `"2026-07-11"` (Review Focus 2)
  - a holiday on Saturday `"2026-07-11"` doesn't change `add {d:"2026-07-10", n:1}` (Review Focus 4)
  - `count {a:"2026-07-06", b:"2026-07-13"}` → `5`, reversed → `-5`, `a == b` → `0`
  - each validation error above
  - property `add_count_agree`: for 2 000 seeded `(d, n)` with `d` a business day and a random holiday set, `count(d, add(d, n)) == n`
  - `count` over `"0000-01-01".."9999-12-31"` returns within the test (no full-span loop)
- [ ] **Step 2: Write the failing JS test** `business_calendar_from_js`:
  - the Fri/Sat example on a `PlainDate`
  - the holiday example on a zoned `DateTime`: `parse('2026-07-10T15:00:00Z').in_zone('America/New_York').add_business_days(1, {holidays:['2026-07-13']}).iso()` → `"2026-07-14T11:00:00-04:00[America/New_York]"`
  - the Task 2 rejections still hold
- [ ] **Step 3: Run the tests and see them fail.**
- [ ] **Step 4: Implement it.** Remove the JS loop and keep the JS `MAX_BUSINESS_DAYS` only as a pre-check that mirrors the Rust constant.
- [ ] **Step 5: Run the tests and see them pass, then run the gates.**
- [ ] **Step 6: Commit** `feat(datetime): caller-supplied business calendars (weekend + holidays) computed in Rust`. Then open the Phase 4 PR, merge after green CI and sync `main`.

## Phase 5 (optional): money conversion

### Task 10: `Money.convert(to, rate, mode?)`

**Files:**
- Modify: `crates/runlet-core/src/js/money.js` (next to `round`, around line 133); `base.d.ts` (`Money.convert(to: CurrencyCode, rate: DecimalInput, mode?: RoundingMode): Money`); `docs/05-decimal.md` (a "Converting currency" section stating the rate direction and that runlet holds no rates)
- Test: `crates/runlet-core/src/engine/money_tests.rs`

**Interfaces:**
- Consumes: the existing `make(amount, currency)` (currency validation) and `fromDec(dec, currency, mode)` (minor-unit rounding).
- Produces: `convert` = `fromDec(D(this.a).mul(D(rate)), to, mode)`, after these checks:
  - the rate is parsed by `D()` and must be greater than 0, else `"convert: rate must be greater than 0"`
  - `to === this.c` → `"convert: already <CUR>"`
  - `to` must be a known currency (the existing unknown-currency error)
  - an unknown `mode` → the existing unknown-mode error

- [ ] **Step 1: Write the failing test** `money_convert`:
  - `$('100.00','USD').convert('EUR','0.9234')` serializes to `{"amount":"92.34","currency":"EUR","minor_units":9234}`
  - `$('100','USD').convert('JPY','157.456').to_string()` → `"15746"`
  - `$('100','USD').convert('BHD','0.37605').to_string()` → `"37.605"`
  - `$('0.05','USD').convert('EUR','0.5', 'down').to_string()` → `"0.02"`
  - each of `convert('USD','1')`, `convert('EUR','0')`, `convert('EUR','-1')`, `convert('XXX','1')` throws with the message above
- [ ] **Step 2: Run it and see it fail.**
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run it and see it pass, then run the gates.**
- [ ] **Step 5: Commit** `feat(money): convert at a caller-supplied rate`. Then open the Phase 5 PR, merge after green CI and sync `main`.

## After the last phase

- [ ] Update `PROJECT.md`:
  - the datetime invariants: PlainDate; durations; `diff_span` round trip; business calendars supplied by the caller, with the caps; no data
  - the money invariant: `convert`
  - the Datetime ADR: why a separate PlainDate type, and why the holiday data is refused
- [ ] Add `README.md` cheat-sheet lines if it lists datetime methods.
