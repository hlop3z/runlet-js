# Money boundary & organization-owned currency data — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Money values leave the sandbox rounded and padded to their currency's minor unit, `format()` becomes locale-neutral, and the currency set becomes operator-configurable without a rebuild.

**Architecture:** Phase 1 (PR 1) changes only `money.js` outward members (S1). Phase 2 (PR 2) moves the ISO 4217 defaults into one JSON file shared by Rust and JS, adds a Rust `currency` module that resolves `add`/`allow`/`disable` into a table, validates it at config load, and hands the resolved table to the sandbox through `HostSettings` → `ExecParams` → one JS global set only when configured.

**Tech Stack:** Rust (runlet-core, runlet), rquickjs/QuickJS JS wrappers, `rust_decimal`, serde/serde_json.

**Spec:** `docs/superpowers/specs/2026-12-17-money-boundary-design.md`

## Global Constraints

- Build/test only inside the Docker container `runlet_build` (native cargo is blocked):
  `docker exec runlet_build sh -c 'cd /work && <cmd>'` from PowerShell.
- Gates, all must pass before each PR: `cargo build`, `cargo clippy` (plain, not `--all-targets`),
  `cargo test`, `cargo test -p runlet-core --no-default-features` (money engine tests compile only
  here), and `cargo fmt --all --check` after the last edit (trust a printed diff over exit code).
- Snake_case for every JS-facing method; no new bare globals beyond internal `__`-prefixed ones.
- Output rounding mode is `half_up` (convention; same as the existing money default).
- Currency code syntax `^[A-Z]{3}$`; exponents integer `0..=4`.
- No per-request cost when `currencies` is not configured (no global set, no JSON parse).
- After any `base.d.ts` change regenerate `container/types.d.ts` = `base.d.ts` + `"\n"` + `http.d.ts`
  (test `types_dts_is_up_to_date` enforces it).
- Breaking changes need no migration (no users yet).
- Each phase is one PR off `main`; merge after green CI, then sync `main`.

## Review Focus

1. **Negative and negative-zero amounts:** `$("-3.1","USD")` prints `"-3.10"`; `$("-0.004","USD")`
   prints `"0.00"` with `minor_units: 0` (never `"-0.00"`). → Task 1 test `money_outward_signs`.
2. **Non-2 exponents:** JPY `$("500.4","JPY")` → `"500"` (no decimal point), BHD `$("1.5","BHD")`
   → `"1.500"`, CLF `$("1","CLF")` → `"1.0000"`. → Task 1 test `money_outward_exponents`.
3. **Over-scaled inputs:** `$("5.000","USD")` → `"5.00"`, `$("0.005","USD")` → `"0.01"`.
   → Task 1 test `money_outward_rounds_half_up`.
4. **Implicit string paths:** string concatenation `"" + m`, `json([m])` inside lists, and dict
   values all use the outward string. → Task 1 test `money_outward_in_containers`.
5. **Config casing:** a lowercase config code (`"usd"` in `add`/`allow`/`disable`) refuses to start;
   a lowercase `default_currency: "usd"` is uppercased and accepted if `USD` is in the set.
   → Task 4 tests `currencies_rejects_lowercase_code`, `default_currency_is_uppercased_for_check`.

---

## Phase 1 — outward money string (PR 1, branch `feat/money-boundary`)

### Task 1: Outward canonical string for money (S1) + locale-neutral `format()`

**Files:**
- Modify: `crates/runlet-core/src/js/money.js` (delete `SYMBOL` at :41-45; change `format`,
  `to_string`, `toString`, `to_number`, `toJSON` at :193-204)
- Modify: `crates/runlet-core/src/js/base.d.ts:216-309` (Money/MoneyJSON doc comments)
- Regenerate: `container/types.d.ts`
- Modify: `docs/05-decimal.md:110-131,175` (format/to_string/json examples, add "localized display
  is your frontend's job — e.g. `Intl.NumberFormat`")
- Modify: `examples/tauri-embed/src/main.rs:43-45` (comments: `"324.75"`, `"USD 324.75"`)
- Test: `crates/runlet-core/src/engine/money_tests.rs` (use the existing `run_script` helper)

**Interfaces:**
- Produces (JS, internal to money.js): `function outward(m) -> string` — exact amount rounded to
  `exponentOf(m.c)` with `half_up`, padded to exactly that many fraction digits, `-0…` normalized
  to unsigned. Task 2 keeps using it unchanged.

- [ ] **Step 1: Write failing tests** in `money_tests.rs`, one `#[test]` each, asserting the JSON
  envelope via `run_script(script, Some("USD"))`:
  - `money_outward_rounds_half_up`: `$("19.99").mul("1.075")` → `to_string()` `"21.49"`,
    `toJSON()` `{"amount":"21.49","currency":"USD","minor_units":2149}`, `to_number()` `21.49`,
    `amount().toString()` `"21.48925"`; `$("5.000")` → `"5.00"`; `$("0.005")` → `"0.01"`;
    `$(5)` → `"5.00"`.
  - `money_outward_signs`: `$("-3.1")` → `"-3.10"`; `$("-0.004")` → to_string `"0.00"`,
    minor_units `0`, format `"USD 0.00"`.
  - `money_outward_exponents`: `$("500.4","JPY")` → `"500"`, format `"JPY 500"`;
    `$("1.5","BHD")` → `"1.500"`; `$("1","CLF")` → `"1.0000"`.
  - `money_format_is_locale_neutral`: `$("21.48925")` → `format()` `"USD 21.49"`;
    `$("1234567.5","EUR")` → `"EUR 1234567.50"` (no grouping); `$(5,"CAD")` → `"CAD 5.00"`.
  - `money_outward_in_containers`: `"" + $("1.5")` → `"1.50"`; `json([$("1.5")])` → amount
    `"1.50"`; `$std.dict({p: $("2")})` serialized → amount `"2.00"`.
  - `money_identity_stays_exact`: `$std.list([$("21.48925"), $("21.49")]).unique().len()` → `2`;
    `$("21.48925").eq($("21.49"))` → `false`.
  Update any existing assertion in `money_tests.rs` that expected a raw/unpadded amount or a
  symbol `format()` (e.g. line ~84 `fmt: gross.format()`).

- [ ] **Step 2: Run and confirm failures**
  Run: `cargo test -p runlet-core --no-default-features money_`
  Expected: the new tests FAIL (raw amounts, `$` symbol).

- [ ] **Step 3: Implement `outward(m)` and rewire members in `money.js`**
  Use `D(m.a).round(exponentOf(m.c), "half_up")` (signature `round(places, mode)`), then pad in
  JS: split on `"."`, right-pad the fraction with `"0"` to the
  exponent, omit `.` when exponent is 0; strip a leading `-` when the rounded value `is_zero()`.
  `to_string`/`toString` return `outward(this)`; `to_number` returns `Number(outward(this))`;
  `format` returns `this.c + " " + outward(this)`; `toJSON` uses `outward(this)` for `amount`
  (`minor_units` unchanged). Leave `__id_key`, `__order_key`, `amount()`, arithmetic untouched.

- [ ] **Step 4: Update `base.d.ts` doc comments** — `format`: "locale-neutral `CODE amount`,
  padded to the ISO 4217 minor unit, e.g. `"USD 5.00"`; localize in your frontend";
  `to_string`/`toString`/`to_number`/`toJSON`: "rounded half-up and padded to the currency's
  minor unit; use `amount()` for full precision". Regenerate `container/types.d.ts`.

- [ ] **Step 5: Run tests** — `cargo test -p runlet-core --no-default-features` and `cargo test`.
  Expected: PASS, including `types_dts_is_up_to_date`.

- [ ] **Step 6: Document localized display with `Intl.NumberFormat` (user requirement).** In
  `docs/05-decimal.md` add a "Showing money to people (frontend)" section, and a short pointer in
  the README money section. It must say: the sandbox (QuickJS) has no `Intl`, so localized display
  happens in the consumer (browser/Node) from the JSON; pass the **string** `amount` (exact,
  `Intl.NumberFormat` accepts decimal strings) and the `currency`; and show this example verbatim:

  ```js
  // Frontend (browser / Node), with a runlet response field
  // total = { "amount": "21.49", "currency": "USD", "minor_units": 2149 }
  const fmt = (m, locale) =>
    new Intl.NumberFormat(locale, { style: "currency", currency: m.currency }).format(m.amount);

  fmt(total, "en-US"); // "$21.49"
  fmt(total, "de-DE"); // "21,49 $"
  fmt(total, "en-CA"); // "US$21.49"
  ```

  Also note: to show the amount without a code inside a script, use `m.to_string()` (`"21.49"`).

- [ ] **Step 6b: Update the tauri example comments and `PROJECT.md`**
  (money bullet ~:244-251: add the outward-string invariant and "format() has no symbols by
  design: locale display belongs to the consumer; half_up output rounding is a convention").

- [ ] **Step 7: Gates + commit + PR**
  `cargo clippy`, `cargo fmt --all --check`, then
  `git commit -m "feat(money): round and pad outward money to the ISO 4217 minor unit"` and open
  PR 1. Merge after green CI; sync `main`; branch `feat/currency-config` for Phase 2.

---

## Phase 2 — organization-owned currency data (PR 2, branch `feat/currency-config`)

### Task 2: One-source ISO 4217 defaults + table refresh

**Files:**
- Create: `crates/runlet-core/src/js/iso4217.json` — a single JSON object `{"AED":2, …}` with
  **every** default code and its exponent (merge today's `KNOWN` + `EXP`), with `BGN` and `ANG`
  removed and `"XCG": 2` added.
- Create: `crates/runlet-core/src/currency.rs` (register `pub mod currency;` in `lib.rs`)
- Modify: `crates/runlet-core/src/money.rs:19` (`MONEY_WRAPPER` built with `concat!`)
- Modify: `crates/runlet-core/src/js/money.js:7-50` (drop `EXP`/`KNOWN`; read the table)
- Test: unit tests inside `currency.rs`; `money_tests.rs`

**Interfaces:**
- Produces (Rust, `runlet_core::currency`):
  - `pub struct CurrencyTable` (wraps `BTreeMap<String, u8>`, `Clone`, `Debug`, `PartialEq`)
  - `impl CurrencyTable { pub fn builtin() -> Self; pub fn contains(&self, code: &str) -> bool;
    pub fn exponent(&self, code: &str) -> Option<u8>; pub fn to_json(&self) -> String }`
  - `builtin()` parses `include_str!("js/iso4217.json")` once (`LazyLock`).
- Produces (JS): money.js resolves its table as
  `globalThis.__currency_table ? JSON.parse(globalThis.__currency_table) : <defaults>`, where
  `<defaults>` is the same JSON spliced in at compile time. `exponentOf(cur)` throws
  `"unknown currency: " + cur` when absent. The defaults must not become a script-visible global:
  build `MONEY_WRAPPER` as
  `concat!("(function (ISO4217_DEFAULTS) {\n", include_str!("js/money.js"), "\n})(", include_str!("js/iso4217.json"), ");")`
  and turn money.js from a self-invoking IIFE into the function body (keep its header comment
  explaining this).

- [ ] **Step 1: Write failing tests**
  - `currency.rs`: `builtin_has_expected_exponents` (USD 2, JPY 0, BHD 3, CLF 4, XCG 2);
    `builtin_drops_withdrawn_codes` (`!contains("BGN")`, `!contains("ANG")`);
    `builtin_json_round_trips` (`to_json()` parses back to the same map).
  - `money_tests.rs`: `money_retired_codes_throw` — `$(1,"BGN")` and `$(1,"ANG")` error
    `"unknown currency: BGN"` / `"…ANG"`; `$(1,"XCG").to_string()` → `"1.00"`.
- [ ] **Step 2: Run, confirm failures** — `cargo test -p runlet-core --no-default-features currency money_retired`.
- [ ] **Step 3: Implement** `iso4217.json`, `currency.rs` (`CurrencyTable` + `builtin`), the
  `concat!` wrapper, and money.js table lookup.
- [ ] **Step 4: Run tests** — both runlet-core test configurations. Expected: PASS (all existing
  money tests unchanged).
- [ ] **Step 5: Commit** — `git commit -m "refactor(money): single-source ISO 4217 defaults; drop BGN/ANG, add XCG"`.

### Task 3: Operator policy resolution + delivery into the sandbox

**Files:**
- Modify: `crates/runlet-core/src/currency.rs`
- Modify: `crates/runlet-core/src/host.rs:54-59` (`HostSettings`), `:400-430` (`ExecParams` fill)
- Modify: `crates/runlet-core/src/engine/types.rs:~214` (`ExecParams`)
- Modify: `crates/runlet-core/src/engine/inject.rs:~236` (set the global)
- Modify: every `ExecParams { … }` / `HostSettings { … }` literal (engine `*_tests.rs`,
  `crates/runlet/src/boot.rs:57-63`, `examples/tauri-embed`) — add the new field as `None`
- Test: `currency.rs` unit tests; `money_tests.rs`

**Interfaces:**
- Consumes: `CurrencyTable` (Task 2).
- Produces (Rust):
  - `#[derive(Deserialize, Default, Debug, Clone)] #[serde(deny_unknown_fields)]
    pub struct CurrencyConfig { #[serde(default)] pub add: BTreeMap<String, u8>,
    pub allow: Option<Vec<String>>, pub disable: Option<Vec<String>> }`
  - `impl CurrencyConfig { pub fn resolve(&self) -> Result<CurrencyTable, String> }`
  - `HostSettings.currencies: Option<CurrencyTable>` (None = built-in defaults)
  - `ExecParams.currency_table: Option<&'a str>` (the host stores `to_json()` once at build as
    `Option<Arc<str>>` and lends it per request)
  - JS global `__currency_table` (string), set in `inject_lazy_std` **only when** `Some`.

`resolve` order and errors (exact messages; each prefixed `currencies: `):
1. both `allow` and `disable` set → `"use either `allow` or `disable`, not both"`
2. any code in `add`/`allow`/`disable` not matching `^[A-Z]{3}$` → `"invalid currency code `{code}` (expected three uppercase letters, ISO 4217)"`
3. any `add` exponent > 4 → `"exponent for `{code}` must be 0..=4"`
4. `allow` present and empty → `"`allow` must list at least one currency"`
5. table = builtin + `add` (override wins)
6. an `allow`/`disable` code not in the table → `"unknown currency `{code}` in `{allow|disable}`"`
7. `allow` mode and an `add` code missing from `allow` → `"`{code}` is in `add` but not in `allow`"`
8. apply `allow` (retain) or `disable` (remove)

- [ ] **Step 1: Write failing unit tests in `currency.rs`**, one per rule above
  (`resolve_rejects_allow_and_disable`, `resolve_rejects_bad_code`, `resolve_rejects_big_exponent`,
  `resolve_rejects_empty_allow`, `resolve_rejects_unknown_in_allow`,
  `resolve_rejects_unknown_in_disable`, `resolve_rejects_add_missing_from_allow`), plus
  `resolve_add_overrides_exponent` (`add: {"JPY": 2}` → `exponent("JPY") == Some(2)`),
  `resolve_allow_keeps_only_listed`, `resolve_disable_removes`, `resolve_default_is_builtin`.
  Also assert serde rejects an unknown key (`{"remove": []}`).
- [ ] **Step 2: Write failing engine test** `money_uses_configured_table` in `money_tests.rs`:
  extend `run_script` with a variant taking `currency_table: Option<&str>`; with
  `{"USD":2,"XTS":3}`: `$(1,"XTS").to_string()` → `"1.000"`, `$(1,"EUR")` → error
  `"unknown currency: EUR"`. With `None`, EUR works (defaults).
- [ ] **Step 3: Run, confirm failures.**
- [ ] **Step 4: Implement** `CurrencyConfig::resolve`, the `HostSettings`/`ExecParams` fields,
  the host's one-time `to_json()`, and the conditional global; add `None` to every literal.
- [ ] **Step 5: Run all gates' tests** (both configurations). Expected: PASS.
- [ ] **Step 6: Commit** — `git commit -m "feat(currency): resolve operator currency policy and deliver it to money"`.

### Task 4: `currencies` in `config.json`, startup validation, docs

**Files:**
- Modify: `crates/runlet/src/config/mod.rs` (new field after `default_currency` ~:103; default)
- Modify: `crates/runlet/src/config/guards.rs:127-139` (`load` validates)
- Modify: `crates/runlet/src/boot.rs:57-63` (pass the resolved table into `HostSettings`)
- Modify: `config.example.json`, `README.md` (money section ~:242-271 + config reference),
  `PROJECT.md` (invariants + decision record), `docs/05-decimal.md`, `docs/deployment.md`
- Test: `crates/runlet/src/config/tests.rs`

**Interfaces:**
- Consumes: `CurrencyConfig`, `CurrencyConfig::resolve`, `CurrencyTable::contains`, `HostSettings.currencies` (Task 3).
- Produces: `Config.currencies: Option<CurrencyConfig>` (`#[serde(default)]`) and
  `Config.currency_table: Option<CurrencyTable>` filled by `load` (`#[serde(skip)]`), consumed by
  `boot`. The CLI `run`/`test` paths go through `boot`, so they inherit it.

- [ ] **Step 1: Write failing tests in `config/tests.rs`** (write a temp `config.json`, call `Config::load`):
  - `currencies_absent_means_builtin` → `currency_table.is_none()`.
  - `currencies_disable_loads` → `{"currencies":{"disable":["USD"]}}` ok; table lacks USD.
  - `currencies_allow_and_disable_refuse` → error contains `not both`.
  - `currencies_rejects_lowercase_code` → `{"currencies":{"add":{"usd":2}}}` error contains `invalid currency code`.
  - `default_currency_must_be_in_set` → `default_currency:"EUR"`, `allow:["USD"]` → error
    `"default_currency `EUR` is not in the configured currencies"`.
  - `default_currency_is_uppercased_for_check` → `default_currency:"usd"`, `allow:["USD"]` → ok.
- [ ] **Step 2: Run, confirm failures** — `cargo test -p runlet config::`.
- [ ] **Step 3: Implement** the field, validation in `load` (after env overrides: resolve; then
  check `default_currency.to_uppercase()` against the resolved table, or the builtin when
  unconfigured), and the `boot` hand-off.
- [ ] **Step 4: Docs** — `config.example.json` gains
  `"currencies": { "add": { "XTS": 2 }, "disable": ["VES"] }` (only codes that exist in the
  built-in table may be disabled, so never use a retired code like BGN in examples); README/deployment: the three keys, the
  exclusive rule, restart-not-rebuild; PROJECT.md: invariant "currency data = built-in ISO 4217
  defaults + operator `currencies`; runlet ships no locale/symbol data", and a decision entry
  citing the no-volatile-data principle and Amendment 180.
- [ ] **Step 5: Run all gates.** Expected: PASS.
- [ ] **Step 6: Commit + PR 2** — `git commit -m "feat(config): operator-owned currencies (add/allow/disable)"`;
  open PR 2; merge after green CI; sync `main`.
