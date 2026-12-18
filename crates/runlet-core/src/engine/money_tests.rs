use super::{ExecOutcome, ExecParams, Profile, run};
use rquickjs::Runtime;
use std::time::Duration;

/// Runs `script` and returns the success `data`/`error` envelope JSON. `default_currency` seeds
/// the construction cascade fallback (the resolved `config.currency` else operator default).
fn run_script(script: &str, default_currency: Option<&str>) -> String {
    run_script_with_table(script, default_currency, None)
}

/// As [`run_script`], with the operator's resolved currency table (`{code: exponent}` JSON).
fn run_script_with_table(
    script: &str,
    default_currency: Option<&str>,
    currency_table: Option<&str>,
) -> String {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let params = ExecParams {
        runtime: &runtime,
        bytecode_cache: None,
        surface: None,
        cache_namespace: None,
        script,
        context_json: "{}",
        timeout: Duration::from_secs(5),
        profile: Profile::Full,
        sys_config: None,
        registry: None,
        enabled_io: &[],
        default_currency,
        currency_table,
        max_ops: 4096,
        max_emit_kind_len: 64,
        log_level: super::LogLevel::Info,
        max_log_entries: 256,
        max_log_entry_bytes: 256 * 1024,
        max_log_total_bytes: 1024 * 1024,
        max_output_size: 0,
        allow_private_targets: false,
    };
    let result = run(&params).unwrap_or_else(|_err| unreachable!());
    match result.outcome {
        ExecOutcome::Success(json) => json,
        ExecOutcome::Error(err) => format!("ERROR: {err:?}"),
    }
}

/// `Decimal` is exact and distinct from `$`; snake_case resolves and the removed camelCase
/// alias is absent (calling it throws a `TypeError`, caught here as `false`).
#[test]
fn decimal_is_exact_and_distinct_from_money() {
    let out = run_script(
        "function handler() { return json({ \
               sum: $std.decimal('0.1').add('0.2').toString(), \
               distinct: $std.decimal !== $, \
               snake: $std.decimal('0').is_zero(), \
               camel_gone: (typeof $std.decimal('0').isZero !== 'function') }); }",
        None,
    );
    assert!(out.contains("\"sum\":\"0.3\""), "exact base-10: {out}");
    assert!(out.contains("\"distinct\":true"), "Decimal !== $: {out}");
    assert!(
        out.contains("\"snake\":true") && out.contains("\"camel_gone\":true"),
        "snake_case resolves and camelCase alias removed: {out}"
    );
}

/// `Decimal` bounded helpers + banker's rounding + cash rounding compose in JS.
#[test]
fn decimal_helpers_and_modes() {
    let out = run_script(
        "function handler() { return json({ \
               clamp: $std.decimal('120').clamp(0, 100).toString(), \
               bankers: $std.decimal('2.5').round(0, 'half_even').toString(), \
               cash: $std.decimal('2.03').round_to('0.05').toString() }); }",
        None,
    );
    assert!(out.contains("\"clamp\":\"100\""), "{out}");
    assert!(
        out.contains("\"bankers\":\"2\""),
        "half_even ties to even: {out}"
    );
    assert!(out.contains("\"cash\":\"2.05\""), "{out}");
}

/// An invoice-with-tax flow: percentages round to the currency precision, `$`/`money` alias.
#[test]
fn money_invoice_with_tax() {
    let out = run_script(
        "function handler() { \
               const net = $('100.00', 'USD'); \
               const gross = net.add_pct(8.25); \
               return json({ gross: gross.to_string(), alias: $std.money === $, \
                 minor: gross.to_minor(), fmt: gross.format() }); }",
        None,
    );
    assert!(out.contains("\"gross\":\"108.25\""), "{out}");
    assert!(out.contains("\"alias\":true"), "{out}");
    assert!(out.contains("\"minor\":10825"), "{out}");
    assert!(out.contains("\"fmt\":\"USD 108.25\""), "{out}");
}

/// A refund split: penny-safe allocation whose shares sum to the total exactly.
#[test]
fn money_refund_split_is_penny_safe() {
    let out = run_script(
        "function handler() { \
               const parts = $('100.00', 'USD').allocate_to(3).map(function (m) { return m.to_string(); }); \
               return json({ parts: parts }); }",
        None,
    );
    assert!(
        out.contains("[\"33.34\",\"33.33\",\"33.33\"]"),
        "equal split sums to 100.00: {out}"
    );
}

/// `div` is overloaded: money ÷ scalar → money, money ÷ same-currency money → a Decimal ratio.
#[test]
fn money_div_overload() {
    let out = run_script(
        "function handler() { \
               const unit = $('99.00', 'USD').div(3).to_string(); \
               const ratio = $('115.00', 'USD').div($('100.00', 'USD')).toString(); \
               return json({ unit: unit, ratio: ratio }); }",
        None,
    );
    // Money arithmetic stays exact (rounding is explicit): 99.00 / 3 keeps the 2-place scale.
    assert!(out.contains("\"unit\":\"33.00\""), "{out}");
    assert!(
        out.contains("\"ratio\":\"1.15\""),
        "money/money ratio: {out}"
    );
}

/// Currency safety: cross-currency add throws a catchable error (no implicit FX).
#[test]
fn money_cross_currency_add_throws() {
    let out = run_script(
        "function handler() { \
               try { $('1.00','USD').add($('1.00','EUR')); return json(null, 'no throw'); } \
               catch (e) { return json({ caught: true }); } }",
        None,
    );
    assert!(out.contains("\"caught\":true"), "{out}");
}

/// The currency cascade: no explicit arg falls back to the resolved default currency.
#[test]
fn money_currency_cascade_uses_default() {
    let out = run_script(
        "function handler() { return json($('19.99')); }",
        Some("EUR"),
    );
    assert!(out.contains("\"currency\":\"EUR\""), "{out}");
    assert!(out.contains("\"minor_units\":1999"), "{out}");
}

/// No currency resolvable → a catchable construction error.
#[test]
fn money_no_currency_throws() {
    let out = run_script(
        "function handler() { \
               try { $('19.99'); return json(null, 'no throw'); } \
               catch (e) { return json({ caught: true }); } }",
        None,
    );
    assert!(out.contains("\"caught\":true"), "{out}");
}

/// Self-describing serialization: JPY (exponent 0) has integer `minor_units`, no ×100.
#[test]
fn money_serializes_self_describing_zero_decimal() {
    let out = run_script(
        "function handler() { return json({ y: $('1000', 'JPY') }); }",
        None,
    );
    assert!(out.contains("\"amount\":\"1000\""), "{out}");
    assert!(out.contains("\"currency\":\"JPY\""), "{out}");
    assert!(out.contains("\"minor_units\":1000"), "not 100000: {out}");
}

/// The ISO 4217 exponent table drives precision: BHD=3, CLF=4 minor units; an unknown code throws.
#[test]
fn money_currency_exponent_table() {
    let bhd = run_script(
        "function handler() { return json($('1.234', 'BHD')); }",
        None,
    );
    assert!(
        bhd.contains("\"minor_units\":1234"),
        "BHD exponent 3: {bhd}"
    );
    let clf = run_script(
        "function handler() { return json($('1.2345', 'CLF')); }",
        None,
    );
    assert!(
        clf.contains("\"minor_units\":12345"),
        "CLF exponent 4: {clf}"
    );
    let bad = run_script(
        "function handler() { \
               try { $('10', 'ZZZ'); return json(null, 'no throw'); } \
               catch (e) { return json({ caught: true }); } }",
        None,
    );
    assert!(
        bad.contains("\"caught\":true"),
        "unknown currency throws: {bad}"
    );
}

/// `convert` multiplies by a caller-supplied rate (1 unit of this currency = `rate` units of
/// `to`) and rounds to the target currency's minor unit; bad inputs throw `convert: …`.
#[test]
fn money_convert() {
    let ok = run_script(
        "function handler() { return json({ \
               eur: $('100.00','USD').convert('EUR','0.9234'), \
               jpy: $('100','USD').convert('JPY','157.456').to_string(), \
               bhd: $('100','USD').convert('BHD','0.37605').to_string(), \
               down: $('0.05','USD').convert('EUR','0.5','down').to_string(), \
               dec: $('10','USD').convert('EUR', $std.decimal('0.5')).to_string() }); }",
        None,
    );
    assert!(
        ok.contains("\"eur\":{\"amount\":\"92.34\",\"currency\":\"EUR\",\"minor_units\":9234}"),
        "{ok}"
    );
    assert!(ok.contains("\"jpy\":\"15746\""), "{ok}");
    assert!(ok.contains("\"bhd\":\"37.605\""), "{ok}");
    assert!(ok.contains("\"down\":\"0.02\""), "{ok}");
    assert!(ok.contains("\"dec\":\"5.00\""), "{ok}");

    let cases = [
        ("convert('USD','1')", "convert: already USD"),
        ("convert('EUR','0')", "convert: rate must be greater than 0"),
        (
            "convert('EUR','-1')",
            "convert: rate must be greater than 0",
        ),
        ("convert('XXX','1')", "convert: unknown currency: XXX"),
        (
            "convert('EUR','1','sideways')",
            "convert: unknown rounding mode: 'sideways'",
        ),
        (
            "convert('EUR','abc')",
            "convert: rate must be a finite number",
        ),
        (
            "convert('EUR', NaN)",
            "convert: rate must be a finite number",
        ),
        (
            "convert('EUR', Infinity)",
            "convert: rate must be a finite number",
        ),
        (
            "convert('EUR', null)",
            "convert: rate must be a finite number",
        ),
        ("convert('EUR')", "convert: rate must be a finite number"),
    ];
    for (call, msg) in cases {
        let out = run_script(
            &format!(
                "function handler() {{ try {{ $('100','USD').{call}; return json(null, 'no throw'); }} \
                 catch (e) {{ return json({{ m: e.message }}); }} }}"
            ),
            None,
        );
        assert!(
            out.contains(&format!("\"m\":\"{msg}\"")),
            "{call} -> {msg}: {out}"
        );
    }
}

/// Outward strings round half-up to the currency minor unit and pad; `amount()` stays exact.
#[test]
fn money_outward_rounds_half_up() {
    let out = run_script(
        "function handler() { const t = $('19.99').mul('1.075'); \
           return json({ s: t.to_string(), j: t, n: t.to_number(), exact: t.amount().toString(), \
             pad: $('5.000').to_string(), tie: $('0.005').to_string(), int: $(5).to_string() }); }",
        Some("USD"),
    );
    assert!(out.contains("\"s\":\"21.49\""), "{out}");
    assert!(
        out.contains("\"j\":{\"amount\":\"21.49\",\"currency\":\"USD\",\"minor_units\":2149}"),
        "{out}"
    );
    assert!(out.contains("\"n\":21.49"), "{out}");
    assert!(out.contains("\"exact\":\"21.48925\""), "{out}");
    assert!(out.contains("\"pad\":\"5.00\""), "{out}");
    assert!(out.contains("\"tie\":\"0.01\""), "{out}");
    assert!(out.contains("\"int\":\"5.00\""), "{out}");
}

/// Negatives keep their sign; a negative that rounds to zero is unsigned.
#[test]
fn money_outward_signs() {
    let out = run_script(
        "function handler() { const z = $('-0.004'); \
           return json({ neg: $('-3.1').to_string(), z: z.to_string(), zm: z.to_minor(), \
             zf: z.format() }); }",
        Some("USD"),
    );
    assert!(out.contains("\"neg\":\"-3.10\""), "{out}");
    assert!(out.contains("\"z\":\"0.00\""), "{out}");
    assert!(out.contains("\"zm\":0"), "{out}");
    assert!(out.contains("\"zf\":\"USD 0.00\""), "{out}");
}

/// Ties round half-up (away from zero for negatives) at the minor unit.
#[test]
fn money_outward_ties_are_half_up() {
    let out = run_script(
        "function handler() { return json({ n: $('-0.005','USD').to_string(), \
           j: $('500.5','JPY').to_string() }); }",
        Some("USD"),
    );
    assert!(out.contains("\"n\":\"-0.01\""), "{out}");
    assert!(out.contains("\"j\":\"501\""), "{out}");
}

/// Padding follows the ISO 4217 exponent: 0, 3 and 4 places.
#[test]
fn money_outward_exponents() {
    let out = run_script(
        "function handler() { return json({ \
           jpy: $('500.4','JPY').to_string(), jf: $('500.4','JPY').format(), \
           bhd: $('1.5','BHD').to_string(), clf: $('1','CLF').to_string() }); }",
        Some("USD"),
    );
    assert!(out.contains("\"jpy\":\"500\""), "{out}");
    assert!(out.contains("\"jf\":\"JPY 500\""), "{out}");
    assert!(out.contains("\"bhd\":\"1.500\""), "{out}");
    assert!(out.contains("\"clf\":\"1.0000\""), "{out}");
}

/// `format()` is `CODE amount`: no symbol, no grouping, no locale.
#[test]
fn money_format_is_locale_neutral() {
    let out = run_script(
        "function handler() { return json({ \
           a: $('21.48925').format(), b: $('1234567.5','EUR').format(), c: $(5,'CAD').format() }); }",
        Some("USD"),
    );
    assert!(out.contains("\"a\":\"USD 21.49\""), "{out}");
    assert!(out.contains("\"b\":\"EUR 1234567.50\""), "{out}");
    assert!(out.contains("\"c\":\"CAD 5.00\""), "{out}");
}

/// Coercion and container serialization all use the outward string.
#[test]
fn money_outward_in_containers() {
    let out = run_script(
        "function handler() { return json({ cat: '' + $('1.5'), arr: json([$('1.5')]), \
           dict: json($std.dict({p: $('2')})) }); }",
        Some("USD"),
    );
    assert!(out.contains("\"cat\":\"1.50\""), "{out}");
    assert!(out.contains(r#"\"amount\":\"1.50\""#), "{out}");
    assert!(out.contains(r#"\"amount\":\"2.00\""#), "{out}");
}

/// Identity and equality stay exact even though output is rounded.
#[test]
fn money_identity_stays_exact() {
    let out = run_script(
        "function handler() { return json({ \
           n: $std.list([$('21.48925'), $('21.49')]).unique().len(), \
           eq: $('21.48925').eq($('21.49')) }); }",
        Some("USD"),
    );
    assert!(out.contains("\"n\":2"), "{out}");
    assert!(out.contains("\"eq\":false"), "{out}");
}

/// Identity ignores scale: `5`, `5.0` and `5.00` dedupe and group as one value (decimal and money),
/// `-0` and `0` share one identity, currency still distinguishes, and the visible value is unchanged.
#[test]
fn identity_ignores_scale() {
    let out = run_script(
        "function handler() { var L = $std.list, D = $std.decimal; return json({ \
           m: L([$('5'), $('5.00'), $('5.0')]).unique().len(), \
           mc: L([$('5', 'USD'), $('5.00', 'EUR')]).unique().len(), \
           d: L([D('5'), D('5.00'), D('5.000')]).unique().len(), \
           z: L([D('-0.00'), D('0'), D('0.0')]).unique().len(), \
           g: L([{ k: $('5') }, { k: $('5.00') }]).group_by('k').keys().len(), \
           out: [$('5.00').to_string(), D('5.00').toString()] }); }",
        Some("USD"),
    );
    assert!(out.contains("\"m\":1"), "{out}");
    assert!(
        out.contains("\"mc\":2"),
        "currency still distinguishes: {out}"
    );
    assert!(out.contains("\"d\":1"), "{out}");
    assert!(out.contains("\"z\":1"), "-0 and 0 share identity: {out}");
    assert!(out.contains("\"g\":1"), "{out}");
    assert!(
        out.contains("\"out\":[\"5.00\",\"5.00\"]"),
        "visible value unchanged: {out}"
    );
}

/// Withdrawn codes (BGN: ISO 4217 Amendment 180; ANG: replaced by XCG) are unknown; XCG works.
#[test]
fn money_retired_codes_throw() {
    for code in ["BGN", "ANG"] {
        let out = run_script(
            &format!(
                "function handler() {{ \
                   try {{ $(1, '{code}'); return json(null, 'no throw'); }} \
                   catch (e) {{ return json({{ msg: e.message }}); }} }}"
            ),
            None,
        );
        assert!(out.contains(&format!("unknown currency: {code}")), "{out}");
    }
    let out = run_script(
        "function handler() { return json({ s: $(1, 'XCG').to_string() }); }",
        None,
    );
    assert!(out.contains("\"s\":\"1.00\""), "{out}");
}

/// An operator-configured table replaces the compiled-in defaults inside the sandbox; with none
/// configured the defaults apply.
#[test]
fn money_uses_configured_table() {
    let table = Some(r#"{"USD":2,"XTS":3}"#);
    let out = run_script_with_table(
        "function handler() { return json({ x: $(1, 'XTS').to_string() }); }",
        None,
        table,
    );
    assert!(out.contains("\"x\":\"1.000\""), "custom exponent: {out}");
    let out = run_script_with_table(
        "function handler() { return json({ x: $(1, 'EUR').to_string() }); }",
        None,
        table,
    );
    assert!(
        out.contains("unknown currency: EUR"),
        "EUR not in table: {out}"
    );
    let out = run_script_with_table(
        "function handler() { return json({ x: $('1', 'EUR').to_string() }); }",
        None,
        None,
    );
    assert!(out.contains("\"x\":\"1.00\""), "defaults allow EUR: {out}");
}

/// Top-level handler code that tries to replace or create `__currency_table` (assignment,
/// `defineProperty`, `delete`) must not change the operator's table, configured or not.
const TAMPER: &str = "try { globalThis.__currency_table = '{\"ZZZ\":9,\"USD\":0}'; } catch (e) {} \
    try { Object.defineProperty(globalThis, '__currency_table', \
        { value: { ZZZ: 9, USD: 0 }, configurable: true }); } catch (e) {} \
    try { delete globalThis.__currency_table; } catch (e) {} \
    function handler() { var r = {}; \
        try { r.zzz = $(1, 'ZZZ').to_string(); } catch (e) { r.zzz = String(e.message); } \
        try { r.eur = $(1, 'EUR').to_string(); } catch (e) { r.eur = String(e.message); } \
        r.usd = $('1.555', 'USD').to_string(); \
        return json(r); }";

#[test]
fn script_cannot_override_unconfigured_table() {
    let out = run_script_with_table(TAMPER, None, None);
    assert!(
        out.contains("unknown currency: ZZZ"),
        "ZZZ stays unknown: {out}"
    );
    assert!(
        out.contains("\"usd\":\"1.56\""),
        "USD stays 2 digits: {out}"
    );
    assert!(out.contains("\"eur\":\"1.00\""), "defaults intact: {out}");
}

#[test]
fn script_cannot_override_configured_table() {
    let out = run_script_with_table(TAMPER, None, Some(r#"{"USD":2}"#));
    assert!(
        out.contains("unknown currency: ZZZ"),
        "ZZZ stays unknown: {out}"
    );
    assert!(
        out.contains("unknown currency: EUR"),
        "EUR stays unknown: {out}"
    );
    assert!(
        out.contains("\"usd\":\"1.56\""),
        "USD stays 2 digits: {out}"
    );
}

/// Prototype tampering before the first `$` use (overriding `hasOwnProperty`, adding a code to
/// `Object.prototype`) must not admit an unknown or disabled currency.
const PROTO_TAMPER: &str = "Object.prototype.hasOwnProperty = function () { return true; }; \
    Object.prototype.ZZZ = 2; \
    function handler() { var r = {}; \
        try { r.zzz = $(1, 'ZZZ').to_string(); } catch (e) { r.zzz = String(e.message); } \
        try { r.eur = $(1, 'EUR').to_string(); } catch (e) { r.eur = String(e.message); } \
        r.usd = $('1.555', 'USD').to_string(); \
        return json(r); }";

#[test]
fn prototype_tamper_cannot_admit_currency() {
    for table in [None, Some(r#"{"USD":2}"#)] {
        let out = run_script_with_table(PROTO_TAMPER, None, table);
        assert!(out.contains("unknown currency: ZZZ"), "{table:?}: {out}");
        assert!(out.contains("\"usd\":\"1.56\""), "{table:?}: {out}");
    }
    let out = run_script_with_table(PROTO_TAMPER, None, Some(r#"{"USD":2}"#));
    assert!(
        out.contains("unknown currency: EUR"),
        "disabled stays disabled: {out}"
    );
}

/// Shadowing `globalThis` with a fake object (carrying its own `__currency_table`) before the first
/// `$` use must not hand money an attacker-chosen table: the lazy build reads the real global.
const GLOBAL_SHADOW: &str = "var real = globalThis, r = {}; \
    real.globalThis = { __currency_table: { ZZZ: 2, USD: 2 }, __default_currency: 'ZZZ', \
        $std: real.$std, Object: Object, JSON: JSON, String: String }; \
    try { r.zzz = $(1, 'ZZZ').to_string(); } catch (e) { r.zzz = String(e.message); } \
    real.globalThis = real; \
    function handler() { \
        try { r.eur = $(1, 'EUR').to_string(); } catch (e) { r.eur = String(e.message); } \
        return json(r); }";

#[test]
fn global_shadow_cannot_swap_currency_table() {
    let out = run_script_with_table(GLOBAL_SHADOW, None, None);
    assert!(out.contains("unknown currency: ZZZ"), "defaults: {out}");
    assert!(out.contains("\"eur\":\"1.00\""), "defaults intact: {out}");
    let out = run_script_with_table(GLOBAL_SHADOW, None, Some(r#"{"USD":2}"#));
    assert!(out.contains("unknown currency: ZZZ"), "configured: {out}");
    assert!(out.contains("unknown currency: EUR"), "configured: {out}");
}

/// The effective table is always a frozen, null-prototype object, configured or not.
#[test]
fn currency_table_has_null_prototype() {
    for table in [None, Some(r#"{"USD":2}"#)] {
        let out = run_script_with_table(
            "function handler() { return json({ ok: Object.getPrototypeOf(__currency_table) === null \
               && Object.isFrozen(__currency_table) }); }",
            None,
            table,
        );
        assert!(out.contains("\"ok\":true"), "{table:?}: {out}");
    }
}

/// The table is a lazy, getter-only, non-configurable accessor: built on first read, memoized
/// (every read is the same object), and calling the native builder directly yields only another
/// genuine table, never a way to change the one `money` reads.
#[test]
fn currency_table_is_lazy_memoized_accessor() {
    let out = run_script_with_table(
        "var d = Object.getOwnPropertyDescriptor(globalThis, '__currency_table'); \
         var direct = __currencyBuild(); \
         function handler() { return json({ \
           accessor: typeof d.get === 'function' && d.set === undefined && !d.configurable, \
           same: __currency_table === __currency_table, \
           direct: direct !== __currency_table && ('XTS' in direct) && !('EUR' in direct), \
           xts: $(1, 'XTS').to_string() }); }",
        None,
        Some(r#"{"USD":2,"XTS":3}"#),
    );
    for want in [
        "\"accessor\":true",
        "\"same\":true",
        "\"direct\":true",
        "\"xts\":\"1.000\"",
    ] {
        assert!(out.contains(want), "{want}: {out}");
    }
}
