use super::{ExecOutcome, ExecParams, Profile, run};
use rquickjs::Runtime;
use std::time::Duration;

/// Runs `script` under `profile` and returns the success `data`/`error` envelope JSON.
fn run_profiled(script: &str, profile: Profile) -> String {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let params = ExecParams {
        runtime: &runtime,
        bytecode_cache: None,
        surface: None,
        cache_namespace: None,
        script,
        context_json: "{}",
        timeout: Duration::from_secs(5),
        profile,
        sys_config: None,
        registry: None,
        enabled_io: &[],
        default_currency: None,
        currency_table: None,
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

/// Convenience: run under the full profile.
fn run_script(script: &str) -> String {
    run_profiled(script, Profile::Full)
}

/// Parsing normalizes RFC 3339 / date-only / epoch millis / a `datetime`; components read UTC.
#[test]
fn parse_forms_and_components() {
    let out = run_script(
        "function handler() { \
               const d = $std.datetime.parse('2026-07-10T13:30:00Z'); \
               return json({ \
                 year: d.year(), month: d.month(), day: d.day(), \
                 hour: d.hour(), minute: d.minute(), \
                 weekday: d.weekday(), quarter: d.quarter(), \
                 doy: d.day_of_year(), dim: d.days_in_month(), \
                 dateOnly: $std.datetime('2026-07-10').iso(), \
                 fromMs: $std.datetime.parse(d.epoch_ms()).eq(d), \
                 passthrough: $std.datetime(d).eq(d) }); }",
    );
    assert!(out.contains("\"year\":2026"), "{out}");
    assert!(
        out.contains("\"month\":7") && out.contains("\"day\":10"),
        "{out}"
    );
    assert!(
        out.contains("\"hour\":13") && out.contains("\"minute\":30"),
        "{out}"
    );
    assert!(out.contains("\"weekday\":5"), "Friday = ISO 5: {out}");
    assert!(out.contains("\"quarter\":3"), "{out}");
    assert!(out.contains("\"doy\":191"), "day-of-year: {out}");
    assert!(out.contains("\"dim\":31"), "July has 31 days: {out}");
    assert!(
        out.contains("\"dateOnly\":\"2026-07-10T00:00:00Z\""),
        "date-only parses to UTC midnight: {out}"
    );
    assert!(
        out.contains("\"fromMs\":true") && out.contains("\"passthrough\":true"),
        "{out}"
    );
}

/// Ambiguous locale strings are rejected (not guessed); unparseable input throws.
#[test]
fn locale_strings_are_not_guessed() {
    let out = run_script(
        "function handler() { \
               try { $std.datetime.parse('07/10/2026'); return json(null, 'no throw'); } \
               catch (e) { return json({ caught: true }); } }",
    );
    assert!(out.contains("\"caught\":true"), "{out}");
}

/// The input profile: RFC 3339 (any of `T`/`t`/space, `Z`/`z`/offset, optional fraction), ISO 8601
/// basic format and `,` decimal sign, and bare dates (calendar, ISO week or ordinal). Reduced
/// precision, offset-less date-times, expanded years and mixed basic/extended strings are rejected.
#[test]
fn parse_profile_rfc3339_and_iso8601() {
    let out = run_script(
        "function handler() { \
               const ok = (s) => { try { return $std.datetime.parse(s).epoch_ms(); } \
                 catch (e) { return 'ERR'; } }; \
               return json({ \
                 space: ok('2026-07-10 13:30:00Z'), lower: ok('2026-07-10t13:30:00z'), \
                 offset: ok('2026-07-10T19:00:00+05:30'), frac: ok('2026-07-10T13:30:00.250Z'), \
                 comma: ok('2026-07-10T13:30:00,25Z'), hourOffset: ok('2026-07-10T15:30:00+02'), \
                 longFrac: ok('2026-07-10T13:30:00.2509999999Z'), \
                 basic: ok('20260710T153000+0200'), basicDate: ok('20260710'), \
                 noSeconds: ok('2026-07-10T13:30Z'), noOffset: ok('2026-07-10T13:30:00'), \
                 expanded: ok('+002026-07-10T13:30:00Z'), badDate: ok('2026-02-30'), \
                 week: ok('2026-W28-5'), ordinal: ok('2026-191'), \
                 mixedTime: ok('2026-07-10T133000Z'), mixedOffset: ok('2026-07-10T13:30:00+0200'), \
                 basicSuffix: ok('20260710T133000Z[Europe/Paris]') }); }",
    );
    for want in [
        "\"space\":1783690200000",
        "\"lower\":1783690200000",
        "\"offset\":1783690200000",
        "\"frac\":1783690200250",
        "\"comma\":1783690200250",
        "\"hourOffset\":1783690200000",
        "\"longFrac\":1783690200250",
        "\"basic\":1783690200000",
        "\"basicDate\":1783641600000",
        "\"noSeconds\":\"ERR\"",
        "\"noOffset\":\"ERR\"",
        "\"expanded\":\"ERR\"",
        "\"badDate\":\"ERR\"",
        "\"week\":1783641600000",
        "\"ordinal\":1783641600000",
        "\"mixedTime\":\"ERR\"",
        "\"mixedOffset\":\"ERR\"",
        "\"basicSuffix\":\"ERR\"",
    ] {
        assert!(out.contains(want), "missing {want}: {out}");
    }
}

/// ISO 8601 week dates (`YYYY-Www-D`, `YYYYWwwD`) and ordinal dates (`YYYY-DDD`, `YYYYDDD`) parse to
/// the same calendar date for `PlainDate` and `DateTime` (midnight UTC); week 53 and day 366 exist
/// only in the years that have them, and out-of-range week/day numbers throw.
#[test]
fn week_and_ordinal_dates() {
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
        "\"w\":\"2026-12-17\"",
        "\"wb\":\"2026-12-17\"",
        "\"o\":\"2026-12-17\"",
        "\"ob\":\"2026-12-17\"",
        "\"cal\":\"2026-12-17\"",
        "\"w53\":\"2020-12-28\"",
        "\"leap\":\"2024-12-31\"",
        "\"dt\":\"2026-12-17T00:00:00Z\"",
        "\"2021-W53-1\":\"threw\"",
        "\"2025-366\":\"threw\"",
        "\"2026-W00-1\":\"threw\"",
        "\"2026-W10-8\":\"threw\"",
        "\"2026-000\":\"threw\"",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
}

/// Each domain words its own week/ordinal errors; a week date past 9999-12-31 (`9999-W52-7` would be
/// 10000-01-02) throws in both rather than yielding a year-10000 value (jiff rejects it outright).
#[test]
fn week_and_ordinal_errors_and_range() {
    let out = run_script(
        "function handler() { var D = $std.datetime, r = {}; \
           function msg(f) { try { f(); return 'ok'; } catch (e) { return String(e.message); } } \
           r.dBad = msg(function () { D.date('2026-W10-8'); }); \
           r.tBad = msg(function () { D.parse('2026-W10-8'); }); \
           r.dEnd = msg(function () { D.date('9999-W52-7'); }); \
           r.tEnd = msg(function () { D.parse('9999-W52-7'); }); \
           r.last = D.date('9999-W52-5').iso(); \
           return json(r); }",
    );
    assert!(
        out.contains("date: cannot parse '2026-W10-8' (invalid ISO week or ordinal date)"),
        "PlainDate wording: {out}"
    );
    assert!(
        out.contains("\"tBad\":\"cannot parse date: '2026-W10-8'\""),
        "DateTime wording: {out}"
    );
    assert!(
        out.contains("\"dEnd\":\"date: cannot parse '9999-W52-7'"),
        "PlainDate past 9999 throws: {out}"
    );
    assert!(
        out.contains("\"tEnd\":\"cannot parse date: '9999-W52-7'\""),
        "DateTime past 9999 throws: {out}"
    );
    assert!(out.contains("\"last\":\"9999-12-31\""), "last day: {out}");
}

/// RFC 9557: a `[zone]` suffix restores the zoned view; an offset that disagrees with the zone is
/// rejected (strict, critical or not), except `Z`/`-00:00` (local offset unknown); a critical
/// unknown tag is rejected, an elective one ignored; numeric-offset suffixes are rejected. A zoned
/// value serializes (iso/JSON) with its suffix and round-trips losslessly.
#[test]
fn rfc9557_zone_suffix() {
    let out = run_script(
        "function handler() { \
               const D = $std.datetime; \
               const p = (s) => { try { return D.parse(s).iso(); } catch (e) { return 'ERR'; } }; \
               const z = D.parse('2026-07-10T13:30:00Z').in_zone('Europe/Paris'); \
               return json({ \
                 consistent: p('2026-07-10T15:30:00+02:00[Europe/Paris]'), \
                 conflict: p('2026-07-10T15:30:00+01:00[Europe/Paris]'), \
                 criticalConflict: p('2026-07-10T15:30:00+01:00[!Europe/Paris]'), \
                 zulu: p('2026-07-10T13:30:00Z[Europe/Paris]'), \
                 unknownOffset: p('2026-07-10T13:30:00-00:00[Europe/Paris]'), \
                 utcOffset: p('2026-07-10T13:30:00+00:00[Europe/Paris]'), \
                 numeric: p('2026-07-10T15:30:00+02:00[+02:00]'), \
                 criticalTag: p('2026-07-10T15:30:00+02:00[Europe/Paris][!x-foo=bar]'), \
                 electiveTag: p('2026-07-10T15:30:00+02:00[Europe/Paris][x-foo=bar]'), \
                 json: JSON.parse(JSON.stringify({ z: z })).z, \
                 roundTrip: D.parse(JSON.parse(JSON.stringify(z))).zone }); }",
    );
    let paris = "\"2026-07-10T15:30:00+02:00[Europe/Paris]\"";
    for want in [
        format!("\"consistent\":{paris}"),
        "\"conflict\":\"ERR\"".to_owned(),
        "\"criticalConflict\":\"ERR\"".to_owned(),
        format!("\"zulu\":{paris}"),
        format!("\"unknownOffset\":{paris}"),
        "\"utcOffset\":\"ERR\"".to_owned(),
        "\"numeric\":\"ERR\"".to_owned(),
        "\"criticalTag\":\"ERR\"".to_owned(),
        format!("\"electiveTag\":{paris}"),
        format!("\"json\":{paris}"),
        "\"roundTrip\":\"Europe/Paris\"".to_owned(),
    ] {
        assert!(out.contains(&want), "missing {want}: {out}");
    }
}

/// Arithmetic on a zoned view follows the local calendar (ISO 8601 / RFC 5545, as Temporal):
/// calendar units keep wall-clock time across DST, clock units are exact, end-of-month clamps in
/// the local calendar, a result in a gap moves forward and one in a fold takes the earlier instant.
#[test]
fn zoned_arithmetic_follows_local_calendar() {
    let out = run_script(
        "function handler() { \
               const D = $std.datetime; \
               const paris = D.parse('2026-03-28T01:30:00+01:00[Europe/Paris]'); \
               const tokyo = D.parse('2026-01-31T08:00:00+09:00[Asia/Tokyo]'); \
               const ny = (s) => D.parse(s + '[America/New_York]'); \
               return json({ \
                 days: paris.add({ days: 2 }).iso(), \
                 hours: paris.add({ hours: 48 }).iso(), \
                 tokyoMonth: tokyo.add({ months: 1 }).iso(), \
                 gap: ny('2026-03-07T02:30:00-05:00').add({ days: 1 }).iso(), \
                 fold: ny('2026-10-31T01:30:00-04:00').add({ days: 1 }).iso(), \
                 laterFold: ny('2026-11-01T01:30:00-05:00').add({ hours: 0 }).iso() }); }",
    );
    for want in [
        "\"days\":\"2026-03-30T01:30:00+02:00[Europe/Paris]\"",
        "\"hours\":\"2026-03-30T02:30:00+02:00[Europe/Paris]\"",
        "\"tokyoMonth\":\"2026-02-28T08:00:00+09:00[Asia/Tokyo]\"",
        "\"gap\":\"2026-03-08T03:30:00-04:00[America/New_York]\"",
        "\"fold\":\"2026-11-01T01:30:00-04:00[America/New_York]\"",
        "\"laterFold\":\"2026-11-01T01:30:00-05:00[America/New_York]\"",
    ] {
        assert!(out.contains(want), "missing {want}: {out}");
    }
}

/// Building from local parts: a DST gap (02:30 on spring-forward day) throws; a fold (01:30 on
/// fall-back day) resolves to the earlier instant (EDT, -04:00).
#[test]
fn from_parts_dst_gap_and_fold() {
    let out = run_script(
        "function handler() { \
               let gap; \
               try { $std.datetime.from({ year: 2026, month: 3, day: 8, hour: 2, minute: 30 }, \
                 'America/New_York'); gap = 'no throw'; } catch (e) { gap = 'threw'; } \
               const fold = $std.datetime.from({ year: 2026, month: 11, day: 1, hour: 1, \
                 minute: 30 }, 'America/New_York'); \
               return json({ gap: gap, fold: fold.iso() }); }",
    );
    assert!(out.contains("\"gap\":\"threw\""), "{out}");
    assert!(out.contains("\"fold\":\"2026-11-01T05:30:00Z\""), "{out}");
}

/// `9999-12-31` is the ubiquitous "no end date" sentinel in enterprise data (SAP, Oracle, SCD2
/// `valid_to`): it must parse, build, bound and round-trip up to its last millisecond. Only a
/// result past year 9999 is out of range.
#[test]
fn end_of_time_sentinel_is_representable() {
    let out = run_script(
        "function handler() { \
               const D = $std.datetime; \
               let past; \
               try { D.parse('9999-12-31').add({ days: 1 }); past = 'no throw'; } \
               catch (e) { past = 'threw'; } \
               return json({ \
                 dateOnly: D.parse('9999-12-31').iso(), \
                 last: D.parse('9999-12-31T23:59:59.999Z').epoch_ms(), \
                 built: D.from({ year: 9999, month: 12, day: 31 }).iso(), \
                 yearEnd: D.parse('9999-06-01').end_of('year').iso(), \
                 fromMs: D.parse(253402300799999).iso(), \
                 nyView: D.parse('9999-12-31T23:00:00Z').in_zone('America/New_York').iso(), \
                 min: D.parse('0001-01-01').epoch_ms(), \
                 past: past }); }",
    );
    for want in [
        "\"dateOnly\":\"9999-12-31T00:00:00Z\"",
        "\"last\":253402300799999",
        "\"built\":\"9999-12-31T00:00:00Z\"",
        "\"yearEnd\":\"9999-12-31T23:59:59.999Z\"",
        "\"fromMs\":\"9999-12-31T23:59:59.999Z\"",
        "\"nyView\":\"9999-12-31T18:00:00-05:00[America/New_York]\"",
        "\"min\":-62135596800000",
        "\"past\":\"threw\"",
    ] {
        assert!(out.contains(want), "missing {want}: {out}");
    }
}

/// Zone names are case-sensitive (the name flows into outputs, and Java/Python consumers reject a
/// mis-cased one); a mis-cased name fails with the canonical spelling as a hint. Links still work.
#[test]
fn zone_names_are_case_sensitive_with_hint() {
    let out = run_script(
        "function handler() { \
               const at = (z) => { try { return $std.datetime.parse('2026-01-01T00:00:00Z') \
                 .in_zone(z).iso(); } catch (e) { return e.message; } }; \
               return json({ lower: at('asia/tokyo'), link: at('US/Eastern'), \
                 utc: at('UTC') }); }",
    );
    assert!(out.contains("did you mean 'Asia/Tokyo'?"), "{out}");
    assert!(
        out.contains("\"link\":\"2025-12-31T19:00:00-05:00[US/Eastern]\""),
        "{out}"
    );
    assert!(
        out.contains("\"utc\":\"2026-01-01T00:00:00+00:00[UTC]\""),
        "{out}"
    );
}

/// A `datetime` value is immutable — every op returns a new value, never mutating the receiver.
#[test]
fn value_is_immutable() {
    let out = run_script(
        "function handler() { \
               const d = $std.datetime.parse('2026-07-10T00:00:00Z'); \
               const next = d.add({ days: 1 }); \
               return json({ before: d.day(), after: next.day(), same: d.eq(next) }); }",
    );
    assert!(out.contains("\"before\":10"), "receiver unchanged: {out}");
    assert!(out.contains("\"after\":11"), "{out}");
    assert!(out.contains("\"same\":false"), "{out}");
}

/// Serialization: a value renders as its RFC 3339 UTC (`Z`) string in `json(...)`.
#[test]
fn serializes_as_rfc3339_utc() {
    let out = run_script(
        "function handler() { \
               return json({ d: $std.datetime.parse('2026-07-10T13:30:00Z'), \
                 ms: $std.datetime.parse('2026-07-10T13:30:00Z').epoch_ms() }); }",
    );
    assert!(out.contains("\"d\":\"2026-07-10T13:30:00Z\""), "{out}");
    assert!(out.contains("\"ms\":1783690200000"), "{out}");
}

/// Calendar month arithmetic clamps end-of-month: Jan 31 + 1 month → Feb 28 (2026 non-leap).
#[test]
fn month_arithmetic_clamps_end_of_month() {
    let out = run_script(
        "function handler() { \
               const d = $std.datetime.from({ year: 2026, month: 1, day: 31 }).add({ months: 1 }); \
               return json({ month: d.month(), day: d.day() }); }",
    );
    assert!(
        out.contains("\"month\":2") && out.contains("\"day\":28"),
        "clamped to Feb 28: {out}"
    );
}

/// Arithmetic that overflows the representable range throws rather than wrapping.
#[test]
fn overflow_throws() {
    let out = run_script(
        "function handler() { \
               try { $std.datetime.parse('2026-07-10T00:00:00Z').add({ years: 100000000000 }); \
                 return json(null, 'no throw'); } \
               catch (e) { return json({ caught: true }); } }",
    );
    assert!(out.contains("\"caught\":true"), "{out}");
}

/// Period boundaries: start/end of month land on the first/last instant of the month.
#[test]
fn period_boundaries() {
    let out = run_script(
        "function handler() { \
               const d = $std.datetime.parse('2026-07-15T12:00:00Z'); \
               return json({ start: d.start_of('month').iso(), end: d.end_of('month').iso(), \
                 qstart: d.start_of('quarter').iso(), \
                 wstart_wd: d.start_of('week').weekday() }); }",
    );
    assert!(out.contains("\"start\":\"2026-07-01T00:00:00Z\""), "{out}");
    assert!(
        out.contains("\"end\":\"2026-07-31T23:59:59.999Z\""),
        "{out}"
    );
    assert!(
        out.contains("\"qstart\":\"2026-07-01T00:00:00Z\""),
        "Q3 starts in July: {out}"
    );
    assert!(out.contains("\"wstart_wd\":1"), "week starts Monday: {out}");
}

/// Weekend-aware business days: Friday + 1 business day → Monday; Saturday is a weekend.
#[test]
fn business_day_helpers() {
    let out = run_script(
        "function handler() { \
               const fri = $std.datetime.parse('2026-07-10T00:00:00Z'); \
               const mon = fri.add_business_days(1); \
               const sat = $std.datetime.parse('2026-07-11T00:00:00Z'); \
               return json({ day: mon.day(), wd: mon.weekday(), \
                 noIsWeekend: typeof sat.is_weekend, satWd: sat.weekday(), \
                 friBusiness: fri.is_business_day() }); }",
    );
    assert!(
        out.contains("\"day\":13") && out.contains("\"wd\":1"),
        "Fri + 1 business day = Mon 13th: {out}"
    );
    assert!(
        out.contains("\"noIsWeekend\":\"undefined\""),
        "is_weekend removed (regional, use is_business_day(cal)): {out}"
    );
    assert!(out.contains("\"satWd\":6"), "{out}");
    assert!(out.contains("\"friBusiness\":true"), "{out}");
}

/// Difference: structured `diff` and whole-unit `diff_in`, both signed.
#[test]
fn difference() {
    let out = run_script(
        "function handler() { \
               const a = $std.datetime.parse('2026-07-10T00:00:00Z'); \
               const b = $std.datetime.parse('2026-07-08T00:00:00Z'); \
               return json({ days: a.diff(b).days, total: a.diff(b).total_ms, \
                 wholeFwd: a.diff_in(b, 'days'), wholeBack: b.diff_in(a, 'days') }); }",
    );
    assert!(out.contains("\"days\":2"), "{out}");
    assert!(out.contains("\"total\":172800000"), "{out}");
    assert!(
        out.contains("\"wholeFwd\":2") && out.contains("\"wholeBack\":-2"),
        "signed whole days: {out}"
    );
}

/// Timezone view: components resolve in-zone, the canonical instant is preserved, boundaries are
/// computed in the zone, and `iso()` renders the zone offset plus its RFC 9557 `[zone]` suffix.
#[test]
fn timezone_view() {
    let out = run_script(
        "function handler() { \
               const d = $std.datetime.parse('2026-07-15T12:00:00Z'); \
               const tokyo = d.in_zone('Asia/Tokyo'); \
               return json({ preserved: tokyo.epoch_ms() === d.epoch_ms(), \
                 hour: tokyo.hour(), day: tokyo.day(), \
                 monthStart: tokyo.start_of('month').iso() }); }",
    );
    assert!(
        out.contains("\"preserved\":true"),
        "instant preserved: {out}"
    );
    assert!(
        out.contains("\"hour\":21"),
        "12:00Z is 21:00 in Tokyo: {out}"
    );
    assert!(out.contains("\"day\":15"), "{out}");
    assert!(
        out.contains("\"monthStart\":\"2026-07-01T00:00:00+09:00[Asia/Tokyo]\""),
        "month start computed + rendered in Tokyo: {out}"
    );
}

/// An unknown IANA zone name throws.
#[test]
fn unknown_zone_throws() {
    let out = run_script(
        "function handler() { \
               try { $std.datetime.parse('2026-07-10T00:00:00Z').in_zone('Mars/Phobos'); \
                 return json(null, 'no throw'); } \
               catch (e) { return json({ caught: true }); } }",
    );
    assert!(out.contains("\"caught\":true"), "{out}");
}

/// Numeric formatting uses locale-neutral tokens; no locale-language names.
#[test]
fn numeric_formatting() {
    let out = run_script(
        "function handler() { \
               return json({ f: $std.datetime.parse('2026-07-10T13:30:05.250Z')\
                 .format('YYYY-MM-DD HH:mm:ss.SSS') }); }",
    );
    assert!(out.contains("\"f\":\"2026-07-10 13:30:05.250\""), "{out}");
}

/// ISO-week reporting follows ISO-8601 (week-year may differ from the calendar year).
#[test]
fn iso_week_reporting() {
    // 2027-01-01 is a Friday → ISO week 53 of week-year 2026.
    let out = run_script(
        "function handler() { \
               const w = $std.datetime.parse('2027-01-01T00:00:00Z').iso_week(); \
               return json({ week: w.week, week_year: w.week_year }); }",
    );
    assert!(
        out.contains("\"week\":53") && out.contains("\"week_year\":2026"),
        "ISO week-year differs from calendar year: {out}"
    );
}

/// Determinism: `$std.datetime.now` is removed (not stubbed) under the deterministic profile, while
/// parsing/components/arithmetic — pure given an explicit instant — still work.
#[test]
fn deterministic_profile_removes_only_now() {
    let out = run_profiled(
        "function handler() { \
               return json({ noNow: typeof $std.datetime.now === 'undefined', \
                 stillParses: $std.datetime.parse('2026-07-10T00:00:00Z').year(), \
                 arithmetic: $std.datetime.parse('2026-07-10T00:00:00Z').add({ days: 1 }).day() }); }",
        Profile::Deterministic,
    );
    assert!(
        out.contains("\"noNow\":true"),
        "$std.datetime.now removed under deterministic profile: {out}"
    );
    assert!(out.contains("\"stillParses\":2026"), "{out}");
    assert!(out.contains("\"arithmetic\":11"), "{out}");
    let out = run_profiled(
        "function handler() { \
               return json({ date: typeof $std.datetime.date, \
                 toDate: typeof $std.datetime.parse('2026-07-10').to_date, \
                 iso: $std.datetime.date('2026-07-10').add({ days: 1 }).iso() }); }",
        Profile::Deterministic,
    );
    assert!(out.contains("\"date\":\"function\""), "{out}");
    assert!(out.contains("\"toDate\":\"function\""), "{out}");
    assert!(out.contains("\"iso\":\"2026-07-11\""), "{out}");
    // The calendar-precision APIs read no clock, so they all work under the deterministic profile.
    let out = run_profiled(
        "function handler() { \
           const D = $std.datetime; const t = D.parse('2026-07-10T15:00:00Z'); \
           const ny = t.in_zone('America/New_York'); const cal = { holidays: ['2026-07-13'] }; \
           return json({ \
             dur: t.add('P1M2DT3H').iso(), \
             dDur: D.date('2026-07-10').sub('P1W').iso(), \
             span: D.parse('2027-03-20T00:00:00Z').diff_span('2026-01-15T00:00:00Z', 'years').iso, \
             dSpan: D.date('2026-07-19').diff_span('2026-07-10', 'weeks').iso, \
             addBiz: ny.add_business_days(1, cal).iso(), \
             isBiz: D.date('2026-07-13').is_business_day(cal), \
             between: ny.business_days_between('2026-07-17', cal), \
             convert: $('100.00', 'USD').convert('EUR', '0.9234').to_string() }); }",
        Profile::Deterministic,
    );
    for expected in [
        "\"dur\":\"2026-08-12T18:00:00Z\"",
        "\"dDur\":\"2026-07-03\"",
        "\"span\":\"P1Y2M5D\"",
        "\"dSpan\":\"P1W2D\"",
        "\"addBiz\":\"2026-07-14T11:00:00-04:00[America/New_York]\"",
        "\"isBiz\":false",
        "\"between\":4",
        "\"convert\":\"",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
    assert!(out.contains("92.34"), "convert under Deterministic: {out}");
    assert!(!out.contains("ERROR"), "{out}");
}

/// The deterministic prune is enforced at the native bridge, not only in the JS wrappers: a script
/// calling `__sys` directly still cannot read the clock or mint a UUID, while pure ops keep working.
#[test]
fn deterministic_profile_bridge_refuses_ambient_ops() {
    let out = run_profiled(
        "function handler() { var r = {}; \
           try { r.now = __sys('datetime', 'now', '{}'); } catch (e) { r.now = 'threw'; } \
           try { r.uuid = __sys('crypto', 'uuid', '{}'); } catch (e) { r.uuid = 'threw'; } \
           r.sha = __sys('crypto', 'sha256', JSON.stringify({ data: 'a' })); \
           r.parse = __sys('datetime', 'parse', JSON.stringify({ input: '2026-07-10' })); \
           return json(r); }",
        Profile::Deterministic,
    );
    assert!(
        out.contains("datetime.now is not available in the deterministic profile"),
        "{out}"
    );
    assert!(
        out.contains("crypto.uuid is not available in the deterministic profile"),
        "{out}"
    );
    assert!(
        out.contains("ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb"),
        "pure op still works: {out}"
    );
    assert!(out.contains("1783641600000"), "parse still works: {out}");
    let out = run_profiled(
        "function handler() { return json({ n: typeof JSON.parse(__sys('datetime','now','{}')).v, \
           u: JSON.parse(__sys('crypto','uuid','{}')).v.length }); }",
        Profile::Full,
    );
    assert!(
        out.contains("\"n\":\"number\"") && out.contains("\"u\":36"),
        "{out}"
    );
}

/// Under the full profile `$std.datetime.now` is present and returns a value.
#[test]
fn full_profile_has_now() {
    let out = run_script(
        "function handler() { \
               return json({ hasNow: typeof $std.datetime.now === 'function', \
                 positive: $std.datetime.now().epoch_ms() > 0 }); }",
    );
    assert!(out.contains("\"hasNow\":true"), "{out}");
    assert!(out.contains("\"positive\":true"), "{out}");
}

/// String operands are parsed, not coerced to NaN (which made every comparison false/equal).
#[test]
fn string_operands_compare_correctly() {
    let out = run_script(
        "function handler() { \
           const d = $std.datetime.parse('2026-07-10T00:00:00Z'); \
           return json({ eqFar: d.eq('2099-01-01'), lt: d.lt('2099-01-01'), \
             eqSame: d.eq('2026-07-10T00:00:00Z'), between: d.is_between('2026-07-01', '2026-07-31'), \
             diff: d.diff('2026-07-08T00:00:00Z').days, diffIn: d.diff_in('2026-07-08', 'days') }); }",
    );
    assert!(
        out.contains("\"eqFar\":false") && out.contains("\"lt\":true"),
        "{out}"
    );
    assert!(
        out.contains("\"eqSame\":true") && out.contains("\"between\":true"),
        "{out}"
    );
    assert!(
        out.contains("\"diff\":2") && out.contains("\"diffIn\":2"),
        "{out}"
    );
}

/// Operands that are neither a datetime, an integer epoch-ms nor a date string throw.
#[test]
fn invalid_operands_throw() {
    let out = run_script(
        "function handler() { \
           const d = $std.datetime.parse('2026-07-10T00:00:00Z'); \
           function msg(f) { try { f(); return 'no error'; } catch (e) { return String(e.message); } } \
           return json({ eq: msg(() => d.eq('not a date')), lt: msg(() => d.lt(NaN)), \
             cmp: msg(() => d.cmp({})), diff: msg(() => d.diff(1.5)) }); }",
    );
    assert!(!out.contains("no error"), "{out}");
    assert!(!out.contains("\"eq\":\"\""), "{out}");
    for key in ["lt", "cmp", "diff"] {
        let needle = format!("\"{key}\":\"{key}: expected a datetime");
        assert!(out.contains(&needle), "{key}: {out}");
    }
}

/// Errors start with the calling method; unknown delta keys and non-string patterns throw; `null`
/// is the same as an omitted zone.
#[test]
fn method_prefixed_errors_and_strict_inputs() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; \
           const msg = (f) => { try { f(); return 'no throw'; } catch (e) { return e.message; } }; \
           const d = D.date('2026-07-10'); const t = D.parse('2026-07-10T02:00:00Z'); \
           return json({ \
             time: msg(() => d.to_datetime('UTC', '25:00')), \
             zoneNum: msg(() => d.to_datetime(5)), \
             timeNum: msg(() => d.to_datetime('UTC', 5)), \
             toDateNum: msg(() => t.to_date(5)), \
             zone: msg(() => d.to_datetime('Nope/Zone')), \
             lt: msg(() => d.lt(5)), \
             ltBad: msg(() => d.lt('bad')), \
             ctor: msg(() => D.date('bad')), \
             addDay: msg(() => t.add({day: 1})), \
             subDay: msg(() => t.sub({day: 1})), \
             dAddDay: msg(() => d.add({day: 1})), \
             dSubMonth: msg(() => d.sub({month: 1})), \
             dClock: msg(() => d.add({hours: 1})), \
             fmtU: msg(() => t.format()), \
             fmtN: msg(() => t.format(5)), \
             dFmtU: msg(() => d.format()), \
             dFmtN: msg(() => d.format(5)), \
             nullDate: D.parse('2026-07-10T02:00:00Z').in_zone('America/New_York') \
               .to_date(null).iso(), \
             nullDt: d.to_datetime(null).iso(), \
             allKeys: t.add({years:1, months:1, weeks:1, days:1, hours:1, minutes:1, seconds:1, ms:1}).iso() \
           }); }",
    );
    for expected in [
        "\"time\":\"to_datetime: invalid time '25:00'",
        "\"zoneNum\":\"to_datetime: zone must be a string\"",
        "\"timeNum\":\"to_datetime: time must be a string\"",
        "\"toDateNum\":\"to_date: zone must be a string\"",
        "\"zone\":\"to_datetime: ",
        "\"lt\":\"lt: expected a date or date string\"",
        "\"ltBad\":\"lt: cannot parse",
        "\"ctor\":\"date: cannot parse",
        "\"addDay\":\"add: unknown unit 'day'\"",
        "\"subDay\":\"sub: unknown unit 'day'\"",
        "\"dAddDay\":\"add: unknown unit 'day'\"",
        "\"dSubMonth\":\"sub: unknown unit 'month'\"",
        "\"dClock\":\"add: a date has no time units\"",
        "\"fmtU\":\"format: pattern must be a string\"",
        "\"fmtN\":\"format: pattern must be a string\"",
        "\"dFmtU\":\"format: pattern must be a string\"",
        "\"dFmtN\":\"format: pattern must be a string\"",
        "\"nullDate\":\"2026-07-09\"",
        "\"nullDt\":\"2026-07-10T00:00:00Z\"",
        "\"allKeys\":\"2027-08-18T03:01:01.001Z\"",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
}

/// `add_business_days` rejects non-integers and unbounded counts instead of looping or truncating.
#[test]
fn add_business_days_rejects_bad_n() {
    let out = run_script(
        "function handler() { \
           const fri = $std.datetime.parse('2026-07-10T00:00:00Z'); \
           function msg(f) { try { f(); return 'no error'; } catch (e) { return String(e.message); } } \
           return json({ frac: msg(() => fri.add_business_days(1.5)), \
             nan: msg(() => fri.add_business_days(NaN)), \
             str: msg(() => fri.add_business_days('2')), \
             big: msg(() => fri.add_business_days(100001)), \
             neg: msg(() => fri.add_business_days(-100001)), \
             ok: fri.add_business_days(100000).iso() }); }",
    );
    assert!(!out.contains("no error"), "{out}");
    for key in ["frac", "nan", "str"] {
        let needle = format!("\"{key}\":\"add_business_days: n must be an integer");
        assert!(out.contains(&needle), "{key}: {out}");
    }
    for key in ["big", "neg"] {
        let needle = format!("\"{key}\":\"add_business_days: |n| exceeds 100000");
        assert!(out.contains(&needle), "{key}: {out}");
    }
    assert!(out.contains("\"ok\":\"2409-10-30T00:00:00Z\""), "{out}");
}

/// Pins the weekday-walk implementation of `add_business_days` (forward/backward, weekend starts,
/// multi-week, the 100000 cap and a zoned DST crossing that keeps wall-clock time).
#[test]
fn add_business_days_pinned() {
    let out = run_script(
        "function handler() { \
           const p = (s) => $std.datetime.parse(s); \
           return json({ \
             fwd10: p('2026-07-10T00:00:00Z').add_business_days(10).iso(), \
             monBack: p('2026-07-13T00:00:00Z').add_business_days(-1).iso(), \
             satFwd: p('2026-07-11T00:00:00Z').add_business_days(1).iso(), \
             satBack: p('2026-07-11T00:00:00Z').add_business_days(-1).iso(), \
             back10: p('2026-07-10T00:00:00Z').add_business_days(-10).iso(), \
             zero: p('2026-07-11T00:00:00Z').add_business_days(0).iso(), \
             cap: p('2026-07-10T00:00:00Z').add_business_days(100000).iso(), \
             capCal: p('2026-07-10T00:00:00Z').add({ days: 140000 }).iso(), \
             dst: p('2026-03-06T02:30:00-05:00').in_zone('America/New_York') \
                    .add_business_days(1).iso() }); }",
    );
    for expected in [
        "\"fwd10\":\"2026-07-24T00:00:00Z\"",
        "\"monBack\":\"2026-07-10T00:00:00Z\"",
        "\"satFwd\":\"2026-07-13T00:00:00Z\"",
        "\"satBack\":\"2026-07-10T00:00:00Z\"",
        "\"back10\":\"2026-06-26T00:00:00Z\"",
        "\"zero\":\"2026-07-11T00:00:00Z\"",
        "\"cap\":\"2409-10-30T00:00:00Z\"",
        "\"capCal\":\"2409-10-30T00:00:00Z\"",
        "\"dst\":\"2026-03-09T02:30:00-04:00[America/New_York]\"",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
}

/// `$std.datetime.date` builds calendar dates: components, clamped arithmetic, JSON, format, compare.
#[test]
fn plain_date_basics() {
    let out = run_script(
        "function handler() { \
           const date = $std.datetime.date; \
           return json({ \
             wd: date('2026-07-10').weekday(), \
             clamp: date('2024-01-31').add({months:1}).iso(), \
             d: date('2026-07-10'), \
             fmt: date('2026-07-10').format('DD/MM/YYYY'), \
             lt: date('2026-07-10').lt('2026-07-11'), \
             rt: date(date('2026-07-10').iso()).eq(date('2026-07-10')), \
             obj: date({year:2026,month:7,day:10}).iso(), \
             sub: date('2026-07-10').sub({weeks:1}).iso(), \
             eom: date('2026-07-10').end_of('month').iso(), \
             btw: date('2026-07-10').is_between('2026-07-01', '2026-07-31'), \
             parts: [date('2026-07-10').year(), date('2026-07-10').quarter(), \
                     date('2026-07-10').day_of_year(), date('2026-07-10').days_in_month()] }); }",
    );
    for expected in [
        "\"wd\":5",
        "\"clamp\":\"2024-02-29\"",
        "\"d\":\"2026-07-10\"",
        "\"fmt\":\"10/07/2026\"",
        "\"lt\":true",
        "\"rt\":true",
        "\"obj\":\"2026-07-10\"",
        "\"sub\":\"2026-07-03\"",
        "\"eom\":\"2026-07-31\"",
        "\"btw\":true",
        "\"parts\":[2026,3,191,31]",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
}

/// Dates and datetimes convert only explicitly, in a named zone.
#[test]
fn plain_date_conversions() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; \
           return json({ \
             ny: D.parse('2026-07-10T02:00:00Z').in_zone('America/New_York').to_date().iso(), \
             utc: D.parse('2026-07-10T02:00:00Z').to_date().iso(), \
             tokyo: D.date('2026-07-10').to_datetime('Asia/Tokyo').iso(), \
             gap: D.date('2026-03-08').to_datetime('America/New_York', '02:30').iso(), \
             zoneArg: D.parse('2026-07-10T02:00:00Z').to_date('Asia/Tokyo').iso(), \
             mid: D.date('2026-07-10').to_datetime().iso() }); }",
    );
    for expected in [
        "\"ny\":\"2026-07-09\"",
        "\"utc\":\"2026-07-10\"",
        "\"tokyo\":\"2026-07-10T00:00:00+09:00[Asia/Tokyo]\"",
        "\"gap\":\"2026-03-08T03:30:00-04:00[America/New_York]\"",
        "\"zoneArg\":\"2026-07-10\"",
        "\"mid\":\"2026-07-10T00:00:00Z\"",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
}

/// Mixing a date with a datetime, a time on a date, or a bad input throws a method-prefixed error.
#[test]
fn plain_date_rejections() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; \
           const msg = (f) => { try { f(); return 'no throw'; } catch (e) { return e.message; } }; \
           return json({ \
             dt: msg(() => D.date('2026-07-10T00:00:00Z')), \
             hours: msg(() => D.date('2026-07-10').add({hours:1})), \
             mins: msg(() => D.date('2026-07-10').sub({minutes:1})), \
             eq: msg(() => D.date('2026-07-10').eq(D.parse('2026-07-10'))), \
             eqRev: msg(() => D.parse('2026-07-10').eq(D.date('2026-07-10'))), \
             fmt: msg(() => D.date('2026-07-10').format('HH')), \
             over: msg(() => D.date('9999-12-31').add({days:1})), \
             unit: msg(() => D.date('2026-07-10').start_of('day')), \
             num: msg(() => D.date('2026-07-10').lt(5)), \
             bad: msg(() => D.date(5)), \
             zone: msg(() => D.date('2026-07-10').to_datetime('Nope/Zone')), \
             ws: msg(() => D.date(' 2026-07-10')), \
             frac: msg(() => D.date('2026-07-10').add({days:1.5})), \
             extra: msg(() => D.date({year:2026, month:7, day:10, hour:13})) }); }",
    );
    for expected in [
        "\"dt\":\"date: expected a calendar date",
        "\"hours\":\"add: a date has no time units\"",
        "\"mins\":\"sub: a date has no time units\"",
        "\"eq\":\"eq: cannot mix a date and a datetime\"",
        "\"eqRev\":\"eq: cannot mix a date and a datetime\"",
        "\"fmt\":\"format: a date has no time tokens\"",
        "\"over\":\"add: ",
        "\"unit\":\"start_of: ",
        "\"num\":\"lt: expected a date or date string\"",
        "\"bad\":\"date: input must be a YYYY-MM-DD string or {year, month, day}\"",
        "\"zone\":\"to_datetime: ",
        "\"ws\":\"date: cannot parse",
        "\"frac\":\"add: ",
        "\"extra\":\"date: unknown field 'hour'\"",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
    assert!(out.contains("\"zone\":\""), "{out}");
    assert!(!out.contains("no throw"), "{out}");
}

/// A date is an immutable value, orders and groups like its ISO string, and survives `list` verbs.
#[test]
fn plain_date_immutable_and_sortable() {
    let out = run_script(
        "function handler() { \
           const date = $std.datetime.date; \
           const a = date('2026-07-10'); \
           try { a.d = '2000-01-01'; } catch (e) { } \
           a.add({days:1}); \
           return json({ same: a.iso(), unchanged: a.d, \
             sorted: $std.list([date('2026-07-12'), date('2026-07-10'), date('2026-07-10')]).unique().sort_by().to_array(), \
             str: String(a)}); }",
    );
    assert!(out.contains("\"same\":\"2026-07-10\""), "{out}");
    assert!(out.contains("\"unchanged\":\"2026-07-10\""), "{out}");
    assert!(out.contains("\"str\":\"2026-07-10\""), "{out}");
    assert!(
        out.contains("\"sorted\":[\"2026-07-10\",\"2026-07-12\"]"),
        "{out}"
    );
}

/// `sort_by` refuses to order keys of different types (a date's key is a string, a datetime's a
/// number) instead of returning an arbitrary order.
#[test]
fn sort_rejects_mixed_types() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; const date = D.date; \
           const msg = (f) => { try { f(); return 'no throw'; } catch (e) { return e.message; } }; \
           return json({ \
             mixed: msg(() => $std.list([date('2026-01-02'), D.parse('2026-01-01T00:00:00Z')]).sort_by()), \
             numStr: msg(() => $std.list([2, 'a']).sort_by()), \
             field: msg(() => $std.list([{k: 1}, {k: 'a'}]).sort_by('k', 'desc')), \
             nulls: $std.list([2, null, 1]).sort_by().to_array(), \
             ok: $std.list([date('2026-01-02'), date('2026-01-01')]).sort_by().to_array() }); }",
    );
    let want = "sort: cannot order values of different types";
    for key in ["mixed", "numStr", "field"] {
        let needle = format!("\"{key}\":\"{want}\"");
        assert!(out.contains(&needle), "{key}: {out}");
    }
    assert!(
        out.contains("\"ok\":[\"2026-01-01\",\"2026-01-02\"]"),
        "{out}"
    );
    assert!(out.contains("\"nulls\":"), "{out}");
}

/// `add`/`sub` accept ISO 8601 duration strings on both value types.
#[test]
fn add_accepts_iso_durations() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; const date = D.date; \
           const msg = (f) => { try { f(); return 'no throw'; } catch (e) { return e.message; } }; \
           return json({ \
             eom: D.parse('2026-01-31T00:00:00Z').add('P1M').iso(), \
             neg: D.parse('2026-01-31T00:00:00Z').sub('-P1D').eq(D.parse('2026-01-31T00:00:00Z').add({days:1})), \
             full: D.parse('2026-01-01T00:00:00Z').add('P1Y2M3W4DT5H6M7.5S').iso(), \
             week: date('2026-07-10').add('P1W').iso(), \
             dsub: date('2026-07-10').sub('P1M').iso(), \
             zero: date('2026-07-10').add('P0D').iso(), \
             clock: msg(() => date('2026-07-10').add('PT1H')), \
             clockSub: msg(() => date('2026-07-10').sub('PT1H')), \
             bad: msg(() => D.parse('2026-01-01T00:00:00Z').add('1 month')), \
             badSub: msg(() => D.parse('2026-01-01T00:00:00Z').sub('P')), \
             fine: msg(() => D.parse('2026-01-01T00:00:00Z').add('PT0.0001S')), \
             dbad: msg(() => date('2026-07-10').add('P1.5D')), \
             huge: msg(() => D.parse('2026-01-01T00:00:00Z').add('P99999999999Y')), \
           }); }",
    );
    for expected in [
        "\"eom\":\"2026-02-28T00:00:00Z\"",
        "\"neg\":true",
        "\"full\":\"2027-03-26T05:06:07.500Z\"",
        "\"week\":\"2026-07-17\"",
        "\"dsub\":\"2026-06-10\"",
        "\"zero\":\"2026-07-10\"",
        "\"clock\":\"add: a date has no time units\"",
        "\"clockSub\":\"sub: a date has no time units\"",
        "\"bad\":\"add: invalid ISO 8601 duration",
        "\"badSub\":\"sub: invalid ISO 8601 duration",
        "\"fine\":\"add: duration finer than milliseconds\"",
        "\"dbad\":\"add: invalid ISO 8601 duration",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
    assert!(!out.contains("\"huge\":\"no throw\""), "{out}");
    assert!(out.contains("\"huge\":\"add: "), "{out}");
}

/// A delta that is neither a plain object nor a string throws with the method prefix.
#[test]
fn add_rejects_non_object_delta() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; const date = D.date; \
           const msg = (f) => { try { f(); return 'no throw'; } catch (e) { return e.message; } }; \
           const t = D.parse('2026-01-01T00:00:00Z'); const d = date('2026-07-10'); \
           return json({ \
             t5: msg(() => t.add(5)), tt: msg(() => t.add(true)), tn: msg(() => t.add(null)), \
             t0: msg(() => t.add()), ts: msg(() => t.sub([1])), \
             d5: msg(() => d.add(5)), dt: msg(() => d.sub(true)), dn: msg(() => d.add(null)), \
             d0: msg(() => d.add()), \
           }); }",
    );
    let add = "add: delta must be a plain object or ISO 8601 duration string";
    let sub = "sub: delta must be a plain object or ISO 8601 duration string";
    for key in ["t5", "tt", "tn", "t0", "d5", "dn", "d0"] {
        assert!(
            out.contains(&format!("\"{key}\":\"{add}\"")),
            "{key}: {out}"
        );
    }
    for key in ["ts", "dt"] {
        assert!(
            out.contains(&format!("\"{key}\":\"{sub}\"")),
            "{key}: {out}"
        );
    }
}

/// Delta values are validated, never coerced: calendar units must be safe integers, clock units
/// finite numbers summing to whole milliseconds; only a plain object (or a string) is a delta.
#[test]
fn add_validates_delta_values() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; const date = D.date; \
           const msg = (f) => { try { return 'no throw: ' + f(); } catch (e) { return e.message; } }; \
           const t = D.parse('2026-01-01T00:00:00Z'); const d = date('2026-07-10'); \
           return json({ \
             tStr: msg(() => t.add({ weeks: '1', days: '2' })), \
             tBool: msg(() => t.add({ days: true })), \
             tNaN: msg(() => t.add({ days: NaN })), \
             tNull: msg(() => t.add({ days: null })), \
             tFrac: msg(() => t.add({ days: 1.5 })), \
             tYears: msg(() => t.sub({ years: 1e300 })), \
             tMonthsSum: msg(() => t.add({ years: Number.MAX_SAFE_INTEGER })), \
             tHalfMs: msg(() => t.add({ ms: 0.5 })), \
             tInf: msg(() => t.add({ hours: Infinity })), \
             tHStr: msg(() => t.add({ hours: '1' })), \
             tSubNaN: msg(() => t.sub({ minutes: NaN })), \
             tSubFine: msg(() => t.sub({ seconds: 0.0005 })), \
             tHuge: msg(() => t.add({ hours: 1e300 })), \
             tDate: msg(() => t.add(d)), \
             tJsDate: msg(() => t.add(new Date(0))), \
             tMap: msg(() => t.sub(new Map())), \
             tOkFrac: t.add({ hours: 1.5 }).iso(), \
             tOk11h: D.parse('2026-07-10T00:00:00Z').add({ hours: 1.1 }).iso(), \
             tOk1005s: D.parse('2026-07-10T00:00:00Z').add({ seconds: 1.005 }).iso(), \
             tOk23h: D.parse('2026-07-10T00:00:00Z').add({ hours: 2.3 }).iso(), \
             tAddFine: msg(() => t.add({ seconds: 0.0005 })), \
             tOkUndef: t.add({ days: undefined, hours: 1 }).iso(), \
             tOkNullProto: t.add(Object.assign(Object.create(null), { days: 1 })).iso(), \
             dStr: msg(() => d.add({ weeks: '1' })), \
             dBool: msg(() => d.add({ days: true })), \
             dNaN: msg(() => d.sub({ days: NaN })), \
             dNull: msg(() => d.add({ days: null })), \
             dDate: msg(() => d.add(new Date(0))), \
             dMap: msg(() => d.add(new Map())), \
             dDt: msg(() => d.add(t)), \
             dSubD: msg(() => d.sub(date('2026-01-01'))), \
             dOkNullProto: d.add(Object.assign(Object.create(null), { days: 1 })).iso(), \
           }); }",
    );
    let add_obj = "add: delta must be a plain object or ISO 8601 duration string";
    let sub_obj = "sub: delta must be a plain object or ISO 8601 duration string";
    for (key, expected) in [
        ("tStr", "add: weeks must be an integer"),
        ("tBool", "add: days must be an integer"),
        ("tNaN", "add: days must be an integer"),
        ("tNull", "add: days must be an integer"),
        ("tFrac", "add: days must be an integer"),
        ("tYears", "sub: years must be an integer"),
        ("tMonthsSum", "add: duration out of range"),
        ("tHalfMs", "add: duration finer than milliseconds"),
        ("tInf", "add: hours must be a number"),
        ("tHStr", "add: hours must be a number"),
        ("tSubNaN", "sub: minutes must be a number"),
        ("tSubFine", "sub: duration finer than milliseconds"),
        ("tHuge", "add: duration out of range"),
        ("tDate", add_obj),
        ("tJsDate", add_obj),
        ("tMap", sub_obj),
        ("tOkFrac", "2026-01-01T01:30:00Z"),
        ("tOk11h", "2026-07-10T01:06:00Z"),
        ("tOk1005s", "2026-07-10T00:00:01.005Z"),
        ("tOk23h", "2026-07-10T02:18:00Z"),
        ("tAddFine", "add: duration finer than milliseconds"),
        ("tOkUndef", "2026-01-01T01:00:00Z"),
        ("tOkNullProto", "2026-01-02T00:00:00Z"),
        ("dStr", "add: weeks must be an integer"),
        ("dBool", "add: days must be an integer"),
        ("dNaN", "sub: days must be an integer"),
        ("dNull", "add: days must be an integer"),
        ("dDate", add_obj),
        ("dMap", add_obj),
        ("dDt", add_obj),
        ("dSubD", sub_obj),
        ("dOkNullProto", "2026-07-11"),
    ] {
        assert!(
            out.contains(&format!("\"{key}\":\"{expected}\"")),
            "{key} → {expected}: {out}"
        );
    }
}

/// An unparsable string operand throws with the calling method's prefix, never the raw parse error.
#[test]
fn datetime_operand_parse_errors_are_prefixed() {
    let out = run_script(
        "function handler() { \
           const t = $std.datetime.parse('2026-01-01T00:00:00Z'); \
           const msg = (f) => { try { f(); return 'no throw'; } catch (e) { return e.message; } }; \
           return json({ lt: msg(() => t.lt('bad')), diff: msg(() => t.diff('bad')), \
             between: msg(() => t.is_between('2025-01-01T00:00:00Z', 'bad')) }); }",
    );
    assert!(out.contains("\"lt\":\"lt: "), "{out}");
    assert!(out.contains("\"diff\":\"diff: "), "{out}");
    assert!(out.contains("\"between\":\"is_between: "), "{out}");
}

/// `diff_span` is a calendar difference (`this − other`) with an ISO 8601 `iso`; `diff_in` gains
/// `months`/`years` from it, and a `date` gains `diff_in` in calendar units.
#[test]
fn diff_span_calendar() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; const date = D.date; \
           const fwd = D.parse('2027-03-20T00:00:00Z').diff_span('2026-01-15T00:00:00Z', 'years'); \
           const back = D.parse('2026-01-15T00:00:00Z').diff_span(D.parse('2027-03-20T00:00:00Z'), 'years'); \
           return json({ \
             fwd: [fwd.years, fwd.months, fwd.days, fwd.iso, fwd.sign], \
             back: [back.years, back.months, back.days, back.iso, back.sign], \
             dflt: D.parse('2026-07-10T13:00:00Z').diff_span('2026-07-08T00:00:00Z').iso, \
             age35: date('2026-07-09').diff_in('1990-07-10', 'years'), \
             age36: date('2026-07-10').diff_in('1990-07-10', 'years'), \
             dst: D.parse('2026-03-09T00:00:00-04:00').in_zone('America/New_York') \
               .diff_span('2026-03-08T00:00:00-05:00', 'days').iso, \
             dstUtc: D.parse('2026-03-09T00:00:00-04:00').diff_span('2026-03-08T00:00:00-05:00', 'days').iso, \
             months: D.parse('2026-03-31T00:00:00Z').diff_in('2026-01-31T00:00:00Z', 'months'), \
             monthsNeg: D.parse('2026-01-31T00:00:00Z').diff_in('2026-03-31T00:00:00Z', 'months'), \
             dspan: date('2027-03-20').diff_span('2026-01-15', 'months').iso, \
             dweeks: date('2026-07-24').diff_in(date('2026-07-10'), 'weeks'), \
             ddays: date('2026-03-09').diff_in('2026-03-08', 'days'), \
             zero: date('2026-07-10').diff_span('2026-07-10').iso, \
             fields: Object.keys(fwd).sort().join(','), \
           }); }",
    );
    for expected in [
        "\"fwd\":[1,2,5,\"P1Y2M5D\",1]",
        "\"back\":[-1,-2,-5,\"-P1Y2M5D\",-1]",
        "\"dflt\":\"P2DT13H\"",
        "\"age35\":35",
        "\"age36\":36",
        "\"dst\":\"P1D\"",
        "\"dstUtc\":\"PT23H\"",
        "\"months\":2",
        "\"monthsNeg\":-2",
        "\"dspan\":\"P14M5D\"",
        "\"dweeks\":2",
        "\"ddays\":1",
        "\"zero\":\"PT0S\"",
        "\"fields\":\"days,hours,iso,minutes,months,ms,seconds,sign,weeks,years\"",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
}

/// Feb 29 anniversaries: jiff (Temporal) counts a year from Feb 29 as complete only once the
/// calendar reaches Mar 1 in a common year — pinned so a jiff upgrade that changes it fails (R2).
#[test]
fn feb29_anniversary_rule() {
    let out = run_script(
        "function handler() { const date = $std.datetime.date; \
           return json({ \
             feb28: date('2027-02-28').diff_in('2024-02-29', 'years'), \
             mar01: date('2027-03-01').diff_in('2024-02-29', 'years'), \
             span: date('2027-02-28').diff_span('2024-02-29', 'years').iso, \
             leap: date('2028-02-29').diff_in('2024-02-29', 'years'), \
           }); }",
    );
    for expected in [
        "\"feb28\":2",
        "\"mar01\":3",
        "\"span\":\"P2Y11M30D\"",
        "\"leap\":4",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
}

/// `diff_span`/`diff_in` errors lead with the method name; mixed types are refused.
#[test]
fn diff_span_errors() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; const date = D.date; \
           const msg = (f) => { try { f(); return 'no throw'; } catch (e) { return e.message; } }; \
           const t = D.parse('2026-07-10T00:00:00Z'); const d = date('2026-07-10'); \
           return json({ \
             unit: msg(() => t.diff_span(t, 'fortnights')), \
             dunit: msg(() => d.diff_span(d, 'hours')), \
             dinunit: msg(() => d.diff_in(d, 'hours')), \
             badStr: msg(() => t.diff_span('bad')), \
             dbadStr: msg(() => d.diff_span('bad')), \
             mixed: msg(() => t.diff_span(d)), \
             dmixed: msg(() => d.diff_span(t)), \
             dinMixed: msg(() => d.diff_in(t, 'days')), \
             tdiff: msg(() => t.diff(d)), \
             tdinMixed: msg(() => t.diff_in(d, 'days')), \
             tdin: msg(() => t.diff_in(t, 'decades')), \
           }); }",
    );
    for expected in [
        "\"unit\":\"diff_span: unknown unit 'fortnights'\"",
        "\"dunit\":\"diff_span: unknown unit 'hours'\"",
        "\"dinunit\":\"diff_in: unknown unit 'hours'\"",
        "\"badStr\":\"diff_span: ",
        "\"dbadStr\":\"diff_span: ",
        "\"mixed\":\"diff_span: cannot mix a date and a datetime\"",
        "\"dmixed\":\"diff_span: cannot mix a date and a datetime\"",
        "\"dinMixed\":\"diff_in: cannot mix a date and a datetime\"",
        "\"tdiff\":\"diff: cannot mix a date and a datetime\"",
        "\"tdinMixed\":\"diff_in: cannot mix a date and a datetime\"",
        "\"tdin\":\"diff_in: unknown unit 'decades'\"",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
}

/// The round trip holds on the receiver's calendar only: `other` must be viewed in the receiver's
/// zone before adding `span.iso`. On another calendar (here UTC) a DST day misses by an hour.
#[test]
fn diff_span_round_trips_on_receiver_calendar() {
    let out = run_script(
        "function handler() { const D = $std.datetime; \
           const t = D.parse('2026-03-09T00:00:00-04:00').in_zone('America/New_York'); \
           const other = D.parse('2026-03-08T00:00:00-05:00'); \
           const span = t.diff_span(other, 'days'); \
           return json({ iso: span.iso, \
             same: other.in_zone('America/New_York').add(span.iso).eq(t), \
             utc: other.add(span.iso).eq(t) }); }",
    );
    assert!(out.contains("\"iso\":\"P1D\""), "{out}");
    assert!(out.contains("\"same\":true"), "{out}");
    assert!(out.contains("\"utc\":false"), "{out}");
}

/// Caller-supplied business calendars (weekend + holidays) on both `PlainDate` and `DateTime`,
/// computed in Rust.
#[test]
fn business_calendar_from_js() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; \
           const fs = { weekend: [5, 6] }; \
           return json({ \
             frisat: D.date('2026-07-09').add_business_days(1, fs).iso(), \
             frisatIs: D.date('2026-07-10').is_business_day(fs), \
             frisatSun: D.date('2026-07-12').is_business_day(fs), \
             dateDefault: D.date('2026-07-10').add_business_days(1).iso(), \
             dateHol: D.date('2026-07-10').add_business_days(1, { holidays: [D.date('2026-07-13')] }).iso(), \
             dateBack: D.date('2026-07-14').add_business_days(-2, { holidays: ['2026-07-13'] }).iso(), \
             dateZeroSat: D.date('2026-07-11').add_business_days(0).iso(), \
             satHol: D.date('2026-07-10').add_business_days(1, { holidays: ['2026-07-11'] }).iso(), \
             between: D.date('2026-07-06').business_days_between('2026-07-13'), \
             betweenNeg: D.date('2026-07-13').business_days_between(D.date('2026-07-06')), \
             betweenHol: D.date('2026-07-06').business_days_between('2026-07-13', { holidays: ['2026-07-08'] }), \
             zoned: D.parse('2026-07-10T15:00:00Z').in_zone('America/New_York') \
                      .add_business_days(1, { holidays: ['2026-07-13'] }).iso(), \
             zonedIs: D.parse('2026-07-11T02:00:00Z').in_zone('America/New_York').is_business_day(), \
             utcIs: D.parse('2026-07-11T02:00:00Z').is_business_day(), \
             zonedBetween: D.parse('2026-07-11T02:00:00Z').in_zone('America/New_York') \
                             .business_days_between('2026-07-13T12:00:00Z'), \
             utcBetween: D.parse('2026-07-11T02:00:00Z').business_days_between(D.parse('2026-07-13T12:00:00Z')), \
             msBetween: D.parse('2026-07-06T00:00:00Z').business_days_between(Date.UTC(2026, 6, 13)), \
             noIsWeekend: typeof D.parse('2026-07-10T00:00:00Z').is_weekend }); }",
    );
    for expected in [
        "\"frisat\":\"2026-07-12\"",
        "\"frisatIs\":false",
        "\"frisatSun\":true",
        "\"dateDefault\":\"2026-07-13\"",
        "\"dateHol\":\"2026-07-14\"",
        "\"dateBack\":\"2026-07-09\"",
        "\"dateZeroSat\":\"2026-07-11\"",
        "\"satHol\":\"2026-07-13\"",
        "\"between\":5",
        "\"betweenNeg\":-5",
        "\"betweenHol\":4",
        "\"zoned\":\"2026-07-14T11:00:00-04:00[America/New_York]\"",
        "\"zonedIs\":true",
        "\"utcIs\":false",
        "\"zonedBetween\":1",
        "\"utcBetween\":0",
        "\"msBetween\":5",
        "\"noIsWeekend\":\"undefined\"",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
}

/// Business-calendar rejections: `n`, the calendar shape and caps, and mixed operand types. Every
/// message leads with the method name or `business calendar:`.
#[test]
fn business_calendar_rejections() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; \
           const d = D.date('2026-07-10'); \
           const t = D.parse('2026-07-10T00:00:00Z'); \
           function msg(f) { try { f(); return 'no error'; } catch (e) { return String(e.message); } } \
           const many = []; for (let i = 0; i < 10001; i++) many.push('2026-07-13'); \
           const trip = { toJSON() { throw new Error('serialized'); } }; \
           function tripwire(len) { const a = []; for (let i = 0; i < len; i++) a.push(trip); return a; } \
           return json({ \
             dFrac: msg(() => d.add_business_days(1.5)), \
             dBig: msg(() => d.add_business_days(100001)), \
             dOk: d.add_business_days(100000).iso(), \
             tOk: t.add_business_days(-100000).iso(), \
             all7: msg(() => d.add_business_days(1, { weekend: [1,2,3,4,5,6,7] })), \
             dup: msg(() => t.is_business_day({ weekend: [6, 6] })), \
             range: msg(() => d.business_days_between('2026-07-13', { weekend: [0] })), \
             tooMany: msg(() => d.add_business_days(1, { holidays: many })), \
             badHol: msg(() => d.is_business_day({ holidays: ['nope'] })), \
             dtHol: msg(() => d.is_business_day({ holidays: [t] })), \
             calType: msg(() => d.add_business_days(1, 5)), \
             calTypeT: msg(() => t.is_business_day('x')), \
             mixD: msg(() => d.business_days_between(t)), \
             badOther: msg(() => d.business_days_between(5)), \
             badOtherT: msg(() => t.business_days_between('nope')), \
             zeroCal: msg(() => d.add_business_days(0, { weekend: [8] })), \
             typo: msg(() => d.add_business_days(1, { holiday: ['2026-07-13'] })), \
             jsHolCap: msg(() => t.business_days_between('2026-07-13T00:00:00Z', { holidays: tripwire(10001) })), \
             jsWkCap: msg(() => d.is_business_day({ weekend: tripwire(8) })), \
             atCap: msg(() => d.is_business_day({ holidays: tripwire(10000) })), \
             outOfRange: msg(() => D.date('9999-12-30').add_business_days(5)) }); }",
    );
    assert!(!out.contains("no error"), "{out}");
    for expected in [
        "\"dFrac\":\"add_business_days: n must be an integer\"",
        "\"dBig\":\"add_business_days: |n| exceeds 100000\"",
        "\"all7\":\"business calendar: weekend cannot be all 7 days\"",
        "\"dup\":\"business calendar: weekend must be distinct ISO weekdays 1-7\"",
        "\"range\":\"business calendar: weekend must be distinct ISO weekdays 1-7\"",
        "\"tooMany\":\"business calendar: more than 10000 holidays\"",
        "\"badHol\":\"business calendar: date: cannot parse 'nope' (expected YYYY-MM-DD)\"",
        "\"dtHol\":\"business calendar: date: expected a calendar date (YYYY-MM-DD), got a date-time\"",
        "\"calType\":\"add_business_days: calendar must be an object\"",
        "\"calTypeT\":\"is_business_day: calendar must be an object\"",
        "\"mixD\":\"business_days_between: cannot mix a date and a datetime\"",
        "\"badOther\":\"business_days_between: expected a date or date string\"",
        "\"zeroCal\":\"business calendar: weekend must be distinct ISO weekdays 1-7\"",
        "\"typo\":\"add_business_days: unknown calendar key 'holiday'\"",
        // O(1) JS pre-checks: an oversize list throws before any entry is serialized.
        "\"jsHolCap\":\"business calendar: more than 10000 holidays\"",
        "\"jsWkCap\":\"business calendar: weekend must be distinct ISO weekdays 1-7\"",
        // At the cap the list is serialized (the tripwire fires), proving the bound is exact.
        "\"atCap\":\"serialized\"",
        "\"outOfRange\":\"add_business_days: date out of range (supported: years 0000-9999)\"",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
    // The JS pre-check and the Rust cap agree: 100000 passes both (a lower Rust cap would fail
    // here), 100001 is refused (the Rust unit test pins the Rust side of the same bound).
    assert!(out.contains("\"dOk\":\"2409-10-30\""), "{out}");
    assert!(out.contains("\"tOk\":"), "{out}");
    assert!(
        out.contains("\"badOtherT\":\"business_days_between: "),
        "{out}"
    );
}

/// On a datetime, `business_days_between` takes a date or a date-only string as that calendar date
/// directly (never as UTC midnight re-viewed in the zone, which is the day before west of UTC);
/// a datetime, epoch ms or date-time string maps to its date in the receiver's view zone.
#[test]
fn datetime_business_days_between_takes_calendar_dates() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; \
           const ny = D.parse('2026-07-10T15:00:00Z').in_zone('America/New_York'); \
           return json({ \
             str: ny.business_days_between('2026-07-17'), \
             basic: ny.business_days_between('20260717'), \
             date: ny.business_days_between(D.date('2026-07-17')), \
             dt: ny.business_days_between('2026-07-17T15:00:00Z'), \
             ms: ny.business_days_between(D.parse('2026-07-17T15:00:00Z').epoch_ms()), \
             back: ny.business_days_between(D.date('2026-07-03')), \
             hol: ny.business_days_between('2026-07-17', { holidays: ['2026-07-13'] }) }); }",
    );
    for expected in [
        "\"str\":5",
        "\"basic\":5",
        "\"date\":5",
        "\"dt\":5",
        "\"ms\":5",
        "\"back\":-5",
        "\"hol\":4",
    ] {
        assert!(out.contains(expected), "{expected}: {out}");
    }
}

/// A business-day result landing in a DST gap moves forward (the `add({days})` rule). Africa/Cairo
/// springs forward 00:00 → 01:00 on Friday 2026-04-24 (last Friday of April), a business day.
#[test]
fn business_days_dst_gap_moves_forward() {
    let out = run_script(
        "function handler() { \
           const D = $std.datetime; \
           const thu = D.parse('2026-04-23T00:30:00+02:00').in_zone('Africa/Cairo'); \
           return json({ \
             thu: thu.iso(), \
             fri: thu.add_business_days(1).iso(), \
             viaAdd: thu.add({ days: 1 }).iso() }); }",
    );
    assert!(
        out.contains("\"thu\":\"2026-04-23T00:30:00+02:00[Africa/Cairo]\""),
        "{out}"
    );
    assert!(
        out.contains("\"fri\":\"2026-04-24T01:30:00+03:00[Africa/Cairo]\""),
        "{out}"
    );
    assert!(
        out.contains("\"viaAdd\":\"2026-04-24T01:30:00+03:00[Africa/Cairo]\""),
        "{out}"
    );
}

/// The business-calendar methods work under the deterministic profile.
#[test]
fn business_calendar_deterministic() {
    let out = run_profiled(
        "function handler() { \
           const D = $std.datetime; \
           return json({ \
             a: D.date('2026-07-10').add_business_days(1, { holidays: ['2026-07-13'] }).iso(), \
             b: D.parse('2026-07-10T00:00:00Z').business_days_between('2026-07-17T00:00:00Z'), \
             c: D.date('2026-07-12').is_business_day({ weekend: [5, 6] }) }); }",
        Profile::Deterministic,
    );
    assert!(out.contains("\"a\":\"2026-07-14\""), "{out}");
    assert!(out.contains("\"b\":5"), "{out}");
    assert!(out.contains("\"c\":true"), "{out}");
}
