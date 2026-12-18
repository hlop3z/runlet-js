# Hardening + Cleanups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the deterministic profile and operator currency policy hold against script tampering, make identity keys scale-free, and tidy the date surface (drop `DateTime.is_weekend`, accept ISO week/ordinal dates) plus docs.

**Architecture:** Enforcement moves to the native side of the bridges (`__sys` knows the profile; the currency table is a natively-built frozen null-prototype object checked with `in`). Identity gets a native `normalize` decimal op. Week/ordinal parsing is one shared Rust helper used by both the `DateTime` and `PlainDate` parse paths.

**Tech Stack:** Rust (rquickjs 0.12, jiff, rust_decimal, regex), embedded JS wrappers.

**Spec:** `docs/superpowers/specs/2026-12-17-hardening-and-cleanups-design.md`

## Global Constraints

- Three PRs, in order: **A** (Tasks 1–2), **B** (Task 3), **C** (Tasks 4–6). Each PR branches from fresh `main` after the previous one merges (the spec commit `deec568` lives on `feat/hardening-cleanups`; PR A carries it).
- No users yet: breaking removals need no migration path or deprecation shim.
- Build/test only via the Docker container (`runlet_build`, see memory `docker-build-workflow`); native cargo is blocked by WDAC.
- Gates before each push, after the last edit: `cargo build`, `cargo clippy` (plain, not `--all-targets`), `cargo test`, `cargo test -p runlet-core --no-default-features`, then `cargo fmt --all --check` LAST.
- All new JS-facing names are snake_case.
- No volatile reference data baked into the binary (weekend tables, CLDR).
- Commit trailer on every commit:
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and
  `Claude-Session: https://claude.ai/code/session_0193VUW6cuUjVCajQENmGWQM`

## Review Focus

1. **Precompiled surface path.** `__stdBuild` loads bytecode blobs when a surface exists; tests use `surface: None`. Changing `MONEY_WRAPPER`'s shape (Task 2) must not break the bytecode path → covered by running the existing `surface_bytecode_tests.rs` / `lazy_std_tests.rs` in Task 2 Step 4.
2. **Deterministic gate vs. the business/date domains.** Only `now` and `uuid` are ambient; every other `__sys` op must keep working under Deterministic → Task 1 test asserts a pure op (`crypto.sha256`, `datetime.parse`) still succeeds via direct `__sys`.
3. **`-0` and zero-scale identity.** `decimal("-0.00")`, `decimal("0")` must share one identity → Task 3 test.
4. **Week 53 / day 366 edges.** `2020-W53-1` valid, `2021-W53-1` invalid; `2024-366` valid, `2025-366` invalid → Task 4 test.
5. **Ordinal vs. basic calendar date ambiguity.** `2026351` (7 digits, ordinal) vs `20261217` (8 digits, calendar) must not be confused → Task 4 test.

---

## PR A — native enforcement

### Task 1: `__sys` refuses ambient ops under the deterministic profile

**Files:**
- Modify: `crates/runlet-core/src/sys/mod.rs` (`register_native`, `inject_sys`, `dispatch`)
- Modify: `crates/runlet-core/src/engine/inject.rs:262` (pass the profile flag)
- Test: `crates/runlet-core/src/engine/datetime_tests.rs` (next to `deterministic_profile_removes_only_now`)

**Interfaces:**
- Produces: `pub(crate) fn register_native(qctx: &Ctx<'_>, sys_config: Option<&SysConfig>, deterministic: bool) -> Result<(), Box<dyn Error + Send + Sync>>`; `fn dispatch(domain: &str, op: &str, payload: &str, secrets: &SecretStore, deterministic: bool) -> Result<Value, String>`. `inject_sys` (public, test/legacy path) passes `false`.

- [ ] **Step 1: Write the failing test** `deterministic_profile_bridge_refuses_ambient_ops`:

```rust
let out = run_profiled(
    "function handler() { var r = {}; \
       try { r.now = __sys('datetime', 'now', '{}'); } catch (e) { r.now = 'threw'; } \
       try { r.uuid = __sys('crypto', 'uuid', '{}'); } catch (e) { r.uuid = 'threw'; } \
       r.sha = __sys('crypto', 'sha256', JSON.stringify({ data: 'a' })); \
       r.parse = __sys('datetime', 'parse', JSON.stringify({ input: '2026-07-10' })); \
       return json(r); }",
    Profile::Deterministic,
);
assert!(out.contains("datetime.now is not available in the deterministic profile"), "{out}");
assert!(out.contains("crypto.uuid is not available in the deterministic profile"), "{out}");
assert!(out.contains("ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb"), "pure op still works: {out}");
assert!(out.contains("1783641600000"), "parse still works: {out}");
// Full profile: both ambient ops still answer.
let out = run_profiled(
    "function handler() { return json({ n: typeof JSON.parse(__sys('datetime','now','{}')).v, \
       u: JSON.parse(__sys('crypto','uuid','{}')).v.length }); }",
    Profile::Full,
);
assert!(out.contains("\"n\":\"number\"") && out.contains("\"u\":36"), "{out}");
```

(`__sys` returns the error envelope `{"error": ...}` as a string rather than throwing, so the message appears in the returned JSON.)

- [ ] **Step 2: Run it, expect FAIL** — `docker exec runlet_build sh -c 'cd /work && cargo test -p runlet-core deterministic_profile_bridge_refuses_ambient_ops'`; expected: the `datetime.now is not available` assertion fails.

- [ ] **Step 3: Implement.** Thread `deterministic: bool` into the `__sys` closure and `dispatch`; before domain routing, `("datetime","now")` → `Err("datetime.now is not available in the deterministic profile")`, `("crypto","uuid")` → `Err("crypto.uuid is not available in the deterministic profile")`. In `inject_lazy_std`, pass `params.profile == Profile::Deterministic` (compute `deterministic` before the `sys::register_native` call and reuse it below). Update `now_millis`'s doc comment: removal is now enforced natively too. Keep the JS prunes.

- [ ] **Step 4: Run, expect PASS** — same command, plus the whole `datetime_tests` module.

- [ ] **Step 5: Commit** — `fix(sys): refuse now/uuid natively under the deterministic profile`.

### Task 2: currency table is always native, null-prototype, checked with `in`

**Files:**
- Modify: `crates/runlet-core/src/engine/inject.rs` (`inject_currency_table`)
- Modify: `crates/runlet-core/src/money.rs` (`MONEY_WRAPPER`, `inject_money` test harness, module docs)
- Modify: `crates/runlet-core/src/js/money.js:1-22`
- Test: `crates/runlet-core/src/engine/money_tests.rs` (after `script_cannot_override_configured_table`)

**Interfaces:**
- Consumes: `currency::CurrencyTable::builtin().to_json()` for the defaults.
- Produces: `globalThis.__currency_table` is ALWAYS a frozen, null-prototype object (never `null`), non-writable/non-configurable, defined before user code. `MONEY_WRAPPER` is the plain `include_str!("js/money.js")` IIFE (no `ISO4217_DEFAULTS` parameter).
- Produces (test harness): `inject_money` defines `__currency_table` the same way (builtin table) so the cfg(test) path matches production.

- [ ] **Step 1: Write the failing test** `prototype_tamper_cannot_admit_currency`:

```rust
const PROTO_TAMPER: &str = "Object.prototype.hasOwnProperty = function () { return true; }; \
    Object.prototype.ZZZ = 2; \
    function handler() { var r = {}; \
        try { r.zzz = $(1, 'ZZZ').to_string(); } catch (e) { r.zzz = String(e.message); } \
        try { r.eur = $(1, 'EUR').to_string(); } catch (e) { r.eur = String(e.message); } \
        r.usd = $('1.555', 'USD').to_string(); \
        return json(r); }";
for table in [None, Some(r#"{"USD":2}"#)] {
    let out = run_script_with_table(PROTO_TAMPER, None, table);
    assert!(out.contains("unknown currency: ZZZ"), "{table:?}: {out}");
    assert!(out.contains("\"usd\":\"1.56\""), "{table:?}: {out}");
}
let out = run_script_with_table(PROTO_TAMPER, None, Some(r#"{"USD":2}"#));
assert!(out.contains("unknown currency: EUR"), "disabled stays disabled: {out}");
```

Also add `currency_table_has_null_prototype`: a script returning `Object.getPrototypeOf(__currency_table) === null && Object.isFrozen(__currency_table)` → `true` for both `None` and `Some(...)`.

- [ ] **Step 2: Run, expect FAIL** — `cargo test -p runlet-core prototype_tamper_cannot_admit_currency currency_table_has_null_prototype`.

- [ ] **Step 3: Implement.**
  - `inject_currency_table(qctx, table: Option<&str>)`: JSON is `table` or `CurrencyTable::builtin().to_json()`; build the object natively with genuine intrinsics (runs before user code): parse, copy into `Object.create(null)`, `Object.freeze`, then define the global property non-writable/non-configurable exactly as today.
  - `money.js`: `var TABLE = globalThis.__currency_table;` and `exponentOf` uses `if (!(cur in TABLE)) throw ...`. Remove the `ISO4217_DEFAULTS` reference and update the header comment.
  - `money.rs`: `MONEY_WRAPPER` becomes `include_str!("js/money.js")` wrapped as a plain IIFE (`(function () { … })();`); `inject_money` (cfg(test)) defines the table via the same builder — expose it from `inject.rs` as `pub(crate) fn define_currency_table(...)` or move it into `money.rs`, whichever keeps one definition.
  - Update the comment on the existing `TAMPER` test and the module docs ("compiled-in defaults arrive as a parameter" no longer true).

- [ ] **Step 4: Run, expect PASS** — the two new tests, then all of `money_tests`, `lazy_std_tests`, `surface_bytecode_tests`, `bytecode_cache_tests`.

- [ ] **Step 5: Gates + commit + PR A.** Commit `fix(money): native null-prototype currency table, membership via in`. Run the full gate list (Global Constraints), push `feat/hardening-cleanups`, open PR A ("Enforce deterministic profile and currency policy natively"), merge after green CI, sync `main`.

## PR B — scale-free identity

### Task 3: `normalize` decimal op; `__id_key` for Decimal and Money

**Files:**
- Modify: `crates/runlet-core/src/decimal.rs` (`dispatch`)
- Modify: `crates/runlet-core/src/js/decimal.js:60`, `crates/runlet-core/src/js/money.js:192`
- Test: `crates/runlet-core/src/engine/money_tests.rs` (next to `money_identity_stays_exact`)

**Interfaces:**
- Produces: native decimal op `"normalize"` → `Decimal::normalize().to_string()` (trailing zeros stripped, `-0` → `0`). `Dec.prototype.__id_key = function () { return call("normalize", this.v); }`. `Money.prototype.__id_key = function () { return D(this.a).__id_key() + " " + this.c; }`.

- [ ] **Step 1: Write the failing test** `identity_ignores_scale`:

```rust
let out = run_script(
    "function handler() { var L = $std.list, D = $std.decimal; return json({ \
       m: L([$('5'), $('5.00'), $('5.0')]).unique().len(), \
       mc: L([$('5', 'USD'), $('5.00', 'EUR')]).unique().len(), \
       d: L([D('5'), D('5.00'), D('5.000')]).unique().len(), \
       z: L([D('-0.00'), D('0'), D('0.0')]).unique().len(), \
       g: Object.keys(L([{ k: $('5') }, { k: $('5.00') }]).group_by('k')).length, \
       out: [$('5.00').to_string(), D('5.00').toString()] }); }",
    Some("USD"),
);
assert!(out.contains("\"m\":1"), "{out}");
assert!(out.contains("\"mc\":2"), "currency still distinguishes: {out}");
assert!(out.contains("\"d\":1"), "{out}");
assert!(out.contains("\"z\":1"), "-0 and 0 share identity: {out}");
assert!(out.contains("\"g\":1"), "{out}");
assert!(out.contains("\"out\":[\"5.00\",\"5.00\"]"), "visible value unchanged: {out}");
```

(If `group_by` returns a dict wrapper rather than a plain object, adapt the key count to its API — read `list.js:189` first.) `money_identity_stays_exact` must keep passing unchanged (`21.48925` ≠ `21.49`).

- [ ] **Step 2: Run, expect FAIL** — `cargo test -p runlet-core identity_ignores_scale`.
- [ ] **Step 3: Implement** the op and the two `__id_key` changes; update the hook comments in both JS files ("scale-free canonical form").
- [ ] **Step 4: Run, expect PASS** — new test + `money_tests` + any list/dict tests.
- [ ] **Step 5: Gates + commit + PR B.** Branch `fix/id-key-scale` from fresh `main`. Commit `fix(decimal): scale-free identity keys for decimal and money`. PR, green CI, merge, sync.

## PR C — date surface + docs

Branch `feat/date-surface-cleanups` from fresh `main`.

### Task 4: ISO 8601 week dates and ordinal dates

**Files:**
- Modify: `crates/runlet-core/src/sys/date.rs` (new helper; `parse_text`)
- Modify: `crates/runlet-core/src/sys/datetime.rs` (`parse_date_str`, `DATE_PATTERN` doc comment)
- Test: `crates/runlet-core/src/engine/datetime_tests.rs`

**Interfaces:**
- Produces: `pub(super) fn parse_week_or_ordinal(text: &str) -> Option<Result<Date, String>>` in `sys/date.rs` — `None` when the text is not week/ordinal-shaped (caller continues with its own patterns), `Some(Err)` when shaped but invalid. Accepted shapes (anchored, ASCII digits): extended `YYYY-Www-D`, `YYYY-DDD`; basic `YYYYWwwD`, `YYYYDDD`. Built with `jiff::civil::ISOWeekDate::new(year, week, weekday)` and `Date::new(year,1,1)` + day-of-year (`with().day_of_year(n)`).
- Both `parse_text` (PlainDate) and `parse_date_str`'s date-only branch (DateTime, midnight UTC) call it first. Week/ordinal **date-times** are out of scope (still rejected).

- [ ] **Step 1: Write the failing test** `week_and_ordinal_dates`:

```rust
let out = run_script(
    "function handler() { var D = $std.datetime, r = {}; \
       r.w = D.date('2026-W51-4').iso(); r.wb = D.date('2026W514').iso(); \
       r.o = D.date('2026-351').iso(); r.ob = D.date('2026351').iso(); \
       r.cal = D.date('20261217').iso(); \
       r.w53 = D.date('2020-W53-1').iso(); r.leap = D.date('2024-366').iso(); \
       r.dt = D.parse('2026-W51-4').iso(); \
       ['2021-W53-1', '2025-366', '2026-W00-1', '2026-W10-8', '2026-000'].forEach(function (s) { \
         try { D.date(s); r[s] = 'ok'; } catch (e) { r[s] = 'threw'; } }); \
       return json(r); }",
);
for expected in [
    "\"w\":\"2026-12-17\"", "\"wb\":\"2026-12-17\"", "\"o\":\"2026-12-17\"",
    "\"ob\":\"2026-12-17\"", "\"cal\":\"2026-12-17\"", "\"w53\":\"2020-12-28\"",
    "\"leap\":\"2024-12-31\"", "\"dt\":\"2026-12-17T00:00:00Z\"",
    "\"2021-W53-1\":\"threw\"", "\"2025-366\":\"threw\"", "\"2026-W00-1\":\"threw\"",
    "\"2026-W10-8\":\"threw\"", "\"2026-000\":\"threw\"",
] {
    assert!(out.contains(expected), "{expected}: {out}");
}
```

Also update any existing test asserting week/ordinal input is rejected (grep `W51`/`ordinal` in `datetime_tests.rs`).

- [ ] **Step 2: Run, expect FAIL** — `cargo test -p runlet-core week_and_ordinal_dates`.
- [ ] **Step 3: Implement** the helper and wire both callers; error text for shaped-but-invalid input: `date: cannot parse '<input>' (invalid ISO week or ordinal date)`. Update `DATE_PATTERN`'s doc (week/ordinal now accepted for dates) and the `parse_text` "expected YYYY-MM-DD" message only if it still reads correctly.
- [ ] **Step 4: Run, expect PASS** — new test + all `datetime_tests`.
- [ ] **Step 5: Commit** — `feat(datetime): accept ISO 8601 week and ordinal dates`.

### Task 5: remove `DateTime.is_weekend()`

**Files:**
- Modify: `crates/runlet-core/src/js/datetime.js:218-223`, `crates/runlet-core/src/js/base.d.ts:472`
- Modify: `crates/runlet-core/src/engine/datetime_tests.rs:360-376` and `:1180`
- Modify: `docs/10-datetime.md:181,213,400`, `PROJECT.md` (Decisions + deliberately-removed list near `:500`)

- [ ] **Step 1: Change the tests first:** `business_day_helpers` drops `satWeekend` and instead asserts `typeof sat.is_weekend === 'undefined'` and `sat.weekday() === 6`; fix the `:1180` `weekendStill` usage the same way (assert absence).
- [ ] **Step 2: Run, expect FAIL** (method still exists).
- [ ] **Step 3: Remove** the method and its comment, the `.d.ts` line, and the doc mentions (replace the `docs/10-datetime.md` example with `fri.weekday(); // 5` and a one-line note pointing to `is_business_day(cal)` with `cal.weekend`). Add to PROJECT.md's deliberately-removed list, using the spec's wording:
  > **`DateTime.is_weekend()`** — removed 2026-12-17 (proposed by Claude). It hardcoded Sat/Sun with no way to override, presenting one region's weekend as fact; weekends are regional (CLDR weekData) and that table is volatile data we don't bake in. Use `is_business_day(cal)` with `cal.weekend`, or `weekday()`. The business-calendar Sat/Sun *default* stays because it is overridable on the same call. Don't re-add.
- [ ] **Step 4: Run, expect PASS** — `datetime_tests`.
- [ ] **Step 5: Commit** — `refactor(datetime)!: remove DateTime.is_weekend (regional, not a fact)`.

### Task 6: docs — BGN example, PlainDate identity

**Files:**
- Modify: `docs/superpowers/specs/2026-12-17-money-boundary-design.md:111`
- Modify: `PROJECT.md` (datetime section, near `:266-282`), `docs/10-datetime.md` (PlainDate section)

- [ ] **Step 1:** Spec example `"disable": ["BGN"]` → `"disable": ["EUR"]` (a code still in the defaults; BGN would now fail validation as unknown).
- [ ] **Step 2:** Add to PROJECT.md and `docs/10-datetime.md`: PlainDate identity (dedupe/group/equality key) is its canonical `YYYY-MM-DD` string, by design — ISO 8601 calendar dates and Temporal `PlainDate` equality are field-wise, and a plain date has no scale or zone to normalize.
- [ ] **Step 3: Gates + commit + PR C.** Commit `docs: PlainDate identity rationale; fix stale BGN example`. Full gate list, push, PR, green CI, merge, sync `main`. Update memory `session-handoff` with the new state.
