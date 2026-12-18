//! The `date` domain of the `__sys` bridge: calendar dates with no time zone, for
//! `$std.datetime.date(...)`.
//!
//! A date is a year, month and day (ISO 8601 calendar date, Temporal `PlainDate`, SQL `DATE`). The
//! wire form is always the canonical string `YYYY-MM-DD`, over the same years 0000..=9999 as the
//! `datetime` domain. Input is `YYYY-MM-DD`, `YYYYMMDD`, an ISO 8601 week date (`YYYY-Www-D`,
//! `YYYYWwwD`) or ordinal date (`YYYY-DDD`, `YYYYDDD`), or `{year, month, day}`; anything carrying a
//! time or offset is rejected so a date is never truncated silently. Calendar-boundary, quarter and
//! zone math is shared with the `datetime` domain, not duplicated.

use jiff::Span;
use jiff::civil::{Date, ISOWeekDate, Time, Weekday};
use serde_json::Value;

use super::datetime::{
    Gap, boundary_date, from_local, local_at, parse_zone, quarter_of, render_pattern, resolve_zone,
    span_json, span_largest,
};
use super::{field_i64, field_str};

/// Error for a string that carries a time or offset.
const GOT_DATE_TIME: &str = "date: expected a calendar date (YYYY-MM-DD), got a date-time";

/// Error for a result outside years 0000..=9999.
const OUT_OF_RANGE: &str = "date out of range (supported: years 0000-9999)";

/// Routes a `date` op.
pub(super) fn date_dispatch(op: &str, payload: &Value) -> Result<Value, String> {
    match op {
        "parse" => date_parse(payload),
        "parts" => date_parts(payload),
        "add" => date_add(payload),
        "start_of" => date_boundary(payload, false),
        "end_of" => date_boundary(payload, true),
        "format" => date_format(payload),
        "of_instant" => date_of_instant(payload),
        "to_instant" => date_to_instant(payload),
        "diff_span" => date_diff_span(payload),
        other => Err(format!("unknown date op: '{other}'")),
    }
}

/// Renders a date as the canonical `YYYY-MM-DD` string.
pub(super) fn canonical(date: Date) -> Value {
    Value::String(format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        date.month(),
        date.day()
    ))
}

/// Passes `date` through when its year is within 0000..=9999 (jiff itself allows negative years).
pub(super) fn supported(date: Date) -> Result<Date, String> {
    if (0..=9999).contains(&date.year()) {
        Ok(date)
    } else {
        Err(OUT_OF_RANGE.to_owned())
    }
}

/// Reads the canonical date in field `d`.
fn field_date(payload: &Value) -> Result<Date, String> {
    parse_text(field_str(payload, "d")?)
}

/// Splits `YYYY-MM-DD` or `YYYYMMDD` into its year, month and day digit groups.
fn split_digits(text: &str) -> Option<(&str, &str, &str)> {
    let groups = if text.len() == 10 && text.get(4..5) == Some("-") && text.get(7..8) == Some("-") {
        (text.get(0..4)?, text.get(5..7)?, text.get(8..10)?)
    } else if text.len() == 8 {
        (text.get(0..4)?, text.get(4..6)?, text.get(6..8)?)
    } else {
        return None;
    };
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    (digits(groups.0) && digits(groups.1) && digits(groups.2)).then_some(groups)
}

/// Whether the text after a date starts a time (`T`/`t`, or a space then a digit) or is an
/// offset-only suffix (`Z`, `+02:00`, `-0500`). Anything else is a plain malformed date.
fn looks_like_time_or_offset(rest: &str) -> bool {
    let mut chars = rest.chars();
    match chars.next() {
        Some('T' | 't') => true,
        Some(' ') => chars.next().is_some_and(|next| next.is_ascii_digit()),
        Some('Z' | 'z') => chars.next().is_none(),
        Some('+' | '-') => {
            let tail = chars.as_str();
            tail.starts_with(|ch: char| ch.is_ascii_digit())
                && tail.chars().all(|ch| ch.is_ascii_digit() || ch == ':')
        }
        _ => false,
    }
}

/// Parses an ISO 8601 week date (`YYYY-Www-D` / `YYYYWwwD`) or ordinal date (`YYYY-DDD` /
/// `YYYYDDD`) for the `date` domain. `None` when `text` has neither shape (the caller goes on with
/// its own patterns); `Some(Err)` when it has the shape but names no date. jiff already rejects a
/// week date past 9999-12-31 (`9999-W52-7`); `supported` keeps the year-range rule explicit anyway.
fn parse_week_or_ordinal(text: &str) -> Option<Result<Date, String>> {
    let invalid = || format!("date: cannot parse '{text}' (invalid ISO week or ordinal date)");
    week_or_ordinal_date(text, invalid).map(|date| date.and_then(supported))
}

/// The shape match behind [`parse_week_or_ordinal`], shared with the `datetime` domain, which
/// passes its own `invalid` wording. `None` = neither shape; `Some(Err(invalid()))` = the shape,
/// but jiff rejects the week, weekday or day (week 53 and day 366 exist only in the years that
/// have them). The date is not range-checked.
pub(super) fn week_or_ordinal_date(
    text: &str,
    invalid: impl FnOnce() -> String,
) -> Option<Result<Date, String>> {
    let bytes = text.as_bytes();
    // Digit groups: (year, week, weekday) for a week date, (year, day-of-year) for an ordinal.
    let (year_txt, week_txt, weekday_txt, day_txt) =
        match (text.len(), bytes.get(4), bytes.get(5), bytes.get(8)) {
            (10, Some(b'-'), Some(b'W'), Some(b'-')) => {
                (text.get(0..4)?, text.get(6..8)?, text.get(9..10)?, "")
            }
            (8, Some(b'W'), _, _) => (text.get(0..4)?, text.get(5..7)?, text.get(7..8)?, ""),
            (8, Some(b'-'), _, _) => (text.get(0..4)?, "", "", text.get(5..8)?),
            (7, _, _, _) => (text.get(0..4)?, "", "", text.get(4..7)?),
            _ => return None,
        };
    let all_digits = [year_txt, week_txt, weekday_txt, day_txt]
        .iter()
        .all(|part| part.bytes().all(|byte| byte.is_ascii_digit()));
    if !all_digits {
        return None;
    }
    let date = if day_txt.is_empty() {
        week_date(year_txt, week_txt, weekday_txt)
    } else {
        ordinal_date(year_txt, day_txt)
    };
    Some(date.ok_or_else(invalid))
}

/// `YYYY`, `ww`, `D` digit groups → the calendar date of that ISO week date, if it exists.
fn week_date(year_txt: &str, week_txt: &str, weekday_txt: &str) -> Option<Date> {
    let weekday = Weekday::from_monday_one_offset(weekday_txt.parse::<i8>().ok()?).ok()?;
    ISOWeekDate::new(
        year_txt.parse::<i16>().ok()?,
        week_txt.parse::<i8>().ok()?,
        weekday,
    )
    .ok()
    .map(ISOWeekDate::date)
}

/// `YYYY`, `DDD` digit groups → the calendar date of that ordinal date, if it exists.
fn ordinal_date(year_txt: &str, day_txt: &str) -> Option<Date> {
    Date::new(year_txt.parse::<i16>().ok()?, 1, 1)
        .ok()?
        .with()
        .day_of_year(day_txt.parse::<i16>().ok()?)
        .build()
        .ok()
}

/// Parses a `YYYY-MM-DD` / `YYYYMMDD` string (or a week/ordinal date, see
/// [`parse_week_or_ordinal`]); jiff validates the calendar. Shared with the
/// `business` domain, which parses holidays with it.
pub(super) fn parse_text(input: &str) -> Result<Date, String> {
    let text = input;
    if let Some(parsed) = parse_week_or_ordinal(text) {
        return parsed;
    }
    let invalid = || format!("date: cannot parse '{input}' (expected YYYY-MM-DD)");
    let Some((year_txt, month_txt, day_txt)) = split_digits(text) else {
        // A valid date followed by a time or offset is a date-time, not a malformed date.
        let has_time = [10, 8].into_iter().any(|width| {
            text.get(..width).and_then(split_digits).is_some()
                && text.get(width..).is_some_and(looks_like_time_or_offset)
        });
        return Err(if has_time {
            GOT_DATE_TIME.to_owned()
        } else {
            invalid()
        });
    };
    let year = year_txt.parse::<i16>().map_err(|_err| invalid())?;
    let month = month_txt.parse::<i8>().map_err(|_err| invalid())?;
    let day = day_txt.parse::<i8>().map_err(|_err| invalid())?;
    Date::new(year, month, day).map_err(|_err| invalid())
}

/// Builds a date from a `{year, month, day}` object. Any other key (`hour`, a typo like `days`)
/// throws instead of being dropped silently.
fn parse_object(parts: &serde_json::Map<String, Value>) -> Result<Date, String> {
    if let Some(key) = parts
        .keys()
        .find(|key| !matches!(key.as_str(), "year" | "month" | "day"))
    {
        return Err(format!("date: unknown field '{key}'"));
    }
    let invalid = || "date: year, month and day must be integers forming a valid date".to_owned();
    let int = |key: &str| parts.get(key).and_then(Value::as_i64).ok_or_else(invalid);
    let year = i16::try_from(int("year")?).map_err(|_err| invalid())?;
    let month = i8::try_from(int("month")?).map_err(|_err| invalid())?;
    let day = i8::try_from(int("day")?).map_err(|_err| invalid())?;
    Date::new(year, month, day)
        .map_err(|_err| invalid())
        .and_then(supported)
}

/// `parse {input}` → canonical `YYYY-MM-DD`.
fn date_parse(payload: &Value) -> Result<Value, String> {
    let date = match payload.get("input") {
        Some(Value::String(text)) => parse_text(text)?,
        Some(Value::Object(parts)) => parse_object(parts)?,
        _ => {
            return Err("date: input must be a YYYY-MM-DD string or {year, month, day}".to_owned());
        }
    };
    Ok(canonical(date))
}

/// `parts {d}` → the calendar-component bundle (same keys as `datetime`'s `parts`, minus the clock).
fn date_parts(payload: &Value) -> Result<Value, String> {
    let date = field_date(payload)?;
    let iso = date.iso_week_date();
    Ok(serde_json::json!({
        "year": date.year(),
        "month": date.month(),
        "day": date.day(),
        "weekday": date.weekday().to_monday_one_offset(),
        "quarter": quarter_of(date.month())?,
        "day_of_year": date.day_of_year(),
        "iso_week": { "week": iso.week(), "week_year": iso.year() },
        "days_in_month": date.days_in_month(),
    }))
}

/// `add {d, months, days}`: months first (end-of-month clamped), then days; signed.
fn date_add(payload: &Value) -> Result<Value, String> {
    let date = field_date(payload)?;
    let months = field_i64(payload, "months")?;
    let days = field_i64(payload, "days")?;
    let overflow = || "date arithmetic overflow".to_owned();
    let span = Span::new()
        .try_months(months)
        .map_err(|_err| overflow())?
        .try_days(days)
        .map_err(|_err| overflow())?;
    date.checked_add(span)
        .map_err(|_err| overflow())
        .and_then(supported)
        .map(canonical)
}

/// `start_of`/`end_of {d, unit}` with `unit` ∈ `week|month|quarter|year`.
fn date_boundary(payload: &Value, end: bool) -> Result<Value, String> {
    let date = field_date(payload)?;
    let unit = field_str(payload, "unit")?;
    if !matches!(unit, "week" | "month" | "quarter" | "year") {
        return Err(format!("unknown boundary unit: '{unit}'"));
    }
    boundary_date(date, unit, end)
        .and_then(supported)
        .map(canonical)
}

/// `format {d, pattern}` with the numeric tokens `YYYY YY MM DD`; clock tokens are an error.
fn date_format(payload: &Value) -> Result<Value, String> {
    let date = field_date(payload)?;
    let pattern = field_str(payload, "pattern")?;
    if ["HH", "mm", "ss", "SSS"]
        .iter()
        .any(|token| pattern.contains(token))
    {
        return Err("format: a date has no time tokens".to_owned());
    }
    Ok(Value::String(render_pattern(
        pattern,
        &date.to_datetime(Time::midnight()),
    )))
}

/// `of_instant {ms, zone?}` → the local calendar date of the instant.
fn date_of_instant(payload: &Value) -> Result<Value, String> {
    let tz = match payload.get("zone") {
        None | Some(Value::Null) => resolve_zone(payload)?,
        Some(Value::String(name)) => parse_zone(name)?,
        Some(_) => return Err("date: zone must be a string".to_owned()),
    };
    let (local, _offset) = local_at(field_i64(payload, "ms")?, &tz)?;
    Ok(canonical(local.date()))
}

/// Parses `HH:mm` or `HH:mm:ss` (two digits each) into a time of day.
fn parse_time(text: &str) -> Result<Time, String> {
    let invalid = || format!("date: invalid time '{text}' (expected HH:mm or HH:mm:ss)");
    let fields = if text.len() == 5 {
        (text.get(0..2), text.get(3..5), Some("00"), text.get(2..3))
    } else if text.len() == 8 && text.get(5..6) == Some(":") {
        (
            text.get(0..2),
            text.get(3..5),
            text.get(6..8),
            text.get(2..3),
        )
    } else {
        return Err(invalid());
    };
    let (Some(hour), Some(minute), Some(second), Some(":")) = fields else {
        return Err(invalid());
    };
    let number = |part: &str| {
        if part.bytes().all(|byte| byte.is_ascii_digit()) {
            part.parse::<i8>().map_err(|_err| invalid())
        } else {
            Err(invalid())
        }
    };
    Time::new(number(hour)?, number(minute)?, number(second)?, 0).map_err(|_err| invalid())
}

/// `to_instant {d, zone?, time?}` → epoch millis. A gap moves forward; a fold takes the earlier time.
fn date_to_instant(payload: &Value) -> Result<Value, String> {
    let date = field_date(payload)?;
    let time = match payload.get("time") {
        None | Some(Value::Null) => Time::midnight(),
        Some(Value::String(text)) => parse_time(text)?,
        Some(_) => return Err("date: time must be a string".to_owned()),
    };
    let tz = match payload.get("zone") {
        None | Some(Value::Null) => resolve_zone(payload)?,
        Some(Value::String(name)) => parse_zone(name)?,
        Some(_) => return Err("date: zone must be a string".to_owned()),
    };
    Ok(Value::from(from_local(
        &tz,
        date.to_datetime(time),
        Gap::MoveForward,
    )?))
}

/// Calendar units a date difference may use: `years`, `months`, `weeks`, `days`.
const DATE_SPAN_UNITS: usize = 4;

/// `diff_span {a, b, largest}` → the calendar span `a − b` from jiff `Date::until`, with `largest`
/// one of `years|months|weeks|days`, so `add(b, span) == a`.
fn date_diff_span(payload: &Value) -> Result<Value, String> {
    let first = parse_text(field_str(payload, "a")?)?;
    let second = parse_text(field_str(payload, "b")?)?;
    let largest = span_largest(payload, DATE_SPAN_UNITS)?;
    let span = second
        .until((largest, first))
        .map_err(|_err| OUT_OF_RANGE.to_owned())?;
    span_json(&span)
}

#[cfg(test)]
mod tests {
    use super::date_dispatch;
    use crate::sys::datetime::datetime_dispatch;
    use serde_json::{Value, json};

    fn call(op: &str, payload: &Value) -> Result<Value, String> {
        date_dispatch(op, payload)
    }

    fn ok_str(op: &str, payload: &Value) -> String {
        call(op, payload).unwrap().as_str().unwrap().to_owned()
    }

    fn ms_of(text: &str) -> i64 {
        datetime_dispatch("parse", &json!({ "input": text })).unwrap()["ms"]
            .as_i64()
            .unwrap()
    }

    /// splitmix64 — a fixed-seed generator so failures reproduce.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
    }

    #[test]
    fn parse_canonicalizes() {
        assert_eq!(ok_str("parse", &json!({"input": "20260710"})), "2026-07-10");
        assert_eq!(
            ok_str("parse", &json!({"input": "2026-07-10"})),
            "2026-07-10"
        );
        let obj = json!({"input": {"year": 2026, "month": 7, "day": 10}});
        assert_eq!(ok_str("parse", &obj), "2026-07-10");
    }

    #[test]
    fn parse_object_rejects_unknown_fields() {
        let extra = json!({"input": {"year": 2026, "month": 7, "day": 10, "hour": 13}});
        assert_eq!(
            call("parse", &extra),
            Err("date: unknown field 'hour'".to_owned())
        );
        let typo = json!({"input": {"year": 2026, "month": 7, "days": 10}});
        assert_eq!(
            call("parse", &typo),
            Err("date: unknown field 'days'".to_owned())
        );
    }

    #[test]
    fn parse_rejects_time() {
        for text in [
            "2026-07-10T00:00:00Z",
            "2026-07-10 10:00",
            "20260710T000000Z",
        ] {
            assert_eq!(
                call("parse", &json!({ "input": text })),
                Err("date: expected a calendar date (YYYY-MM-DD), got a date-time".to_owned()),
                "{text}"
            );
        }
    }

    #[test]
    fn parse_offset_only_suffix_is_date_time() {
        for text in ["2026-07-10Z", "2026-07-10+02:00", "2026-07-10-05:00"] {
            assert_eq!(
                call("parse", &json!({ "input": text })),
                Err(super::GOT_DATE_TIME.to_owned()),
                "{text}"
            );
        }
        let junk = call("parse", &json!({"input": "2026-07-10 foo"})).unwrap_err();
        assert!(junk.starts_with("date: cannot parse"), "{junk}");
    }

    #[test]
    fn parse_rejects_surrounding_whitespace() {
        for text in [" 2026-07-10", "2026-07-10 ", "\t2026-07-10"] {
            let err = call("parse", &json!({ "input": text })).unwrap_err();
            assert!(err.starts_with("date: cannot parse"), "{text}: {err}");
        }
    }

    #[test]
    fn of_instant_rejects_non_string_zone() {
        assert_eq!(
            call("of_instant", &json!({"ms": 0, "zone": 5})),
            Err("date: zone must be a string".to_owned())
        );
    }

    #[test]
    fn parse_rejects_invalid() {
        for text in [
            "2026-02-30",
            "2026-7-1",
            "",
            "abc",
            "2026-13-01",
            "２０２６-07-10",
        ] {
            assert!(call("parse", &json!({ "input": text })).is_err(), "{text}");
        }
        assert!(
            call(
                "parse",
                &json!({"input": {"year": 2026, "month": 2, "day": 30}})
            )
            .is_err()
        );
        assert!(
            call(
                "parse",
                &json!({"input": {"year": -1, "month": 1, "day": 1}})
            )
            .is_err()
        );
        assert!(call("parse", &json!({"input": 5})).is_err());
    }

    #[test]
    fn add_clamps() {
        let out = call("add", &json!({"d": "2024-01-31", "months": 1, "days": 0}));
        assert_eq!(out, Ok(json!("2024-02-29")));
    }

    #[test]
    fn range_edges() {
        assert!(call("add", &json!({"d": "9999-12-31", "months": 0, "days": 1})).is_err());
        assert!(call("add", &json!({"d": "0000-01-01", "months": 0, "days": -1})).is_err());
        assert!(call("start_of", &json!({"d": "0000-01-01", "unit": "week"})).is_err());
        assert!(call("end_of", &json!({"d": "9999-12-31", "unit": "week"})).is_err());
    }

    #[test]
    fn parts_and_boundaries() {
        let parts = call("parts", &json!({"d": "2026-07-10"})).unwrap();
        assert_eq!(parts["weekday"], 5);
        assert_eq!(parts["quarter"], 3);
        assert_eq!(parts["day_of_year"], 191);
        assert_eq!(parts["days_in_month"], 31);
        assert_eq!(parts["iso_week"], json!({"week": 28, "week_year": 2026}));
        assert_eq!(
            ok_str("start_of", &json!({"d": "2026-07-10", "unit": "week"})),
            "2026-07-06"
        );
        assert_eq!(
            ok_str("end_of", &json!({"d": "2026-07-10", "unit": "quarter"})),
            "2026-09-30"
        );
        assert!(call("start_of", &json!({"d": "2026-07-10", "unit": "day"})).is_err());
    }

    #[test]
    fn format_tokens() {
        let fmt = |p: &str| call("format", &json!({"d": "2026-07-10", "pattern": p}));
        assert_eq!(fmt("YYYY/MM/DD YY"), Ok(json!("2026/07/10 26")));
        for p in ["HH", "mm", "ss", "SSS"] {
            assert_eq!(fmt(p), Err("format: a date has no time tokens".to_owned()));
        }
    }

    #[test]
    fn of_instant_zone() {
        let ms = ms_of("2026-07-10T02:00:00Z");
        let out = call("of_instant", &json!({"ms": ms, "zone": "America/New_York"}));
        assert_eq!(out, Ok(json!("2026-07-09")));
        assert_eq!(
            call("of_instant", &json!({"ms": ms})),
            Ok(json!("2026-07-10"))
        );
    }

    #[test]
    fn to_instant_gap() {
        let out = call(
            "to_instant",
            &json!({"d": "2026-03-08", "zone": "America/New_York", "time": "02:30"}),
        );
        assert_eq!(out, Ok(json!(ms_of("2026-03-08T07:30:00Z"))));
        assert_eq!(
            call("to_instant", &json!({"d": "2026-03-08"})),
            Ok(json!(ms_of("2026-03-08T00:00:00Z")))
        );
        assert_eq!(
            call(
                "to_instant",
                &json!({"d": "2026-03-08", "time": "01:02:03"})
            ),
            Ok(json!(ms_of("2026-03-08T01:02:03Z")))
        );
        assert!(call("to_instant", &json!({"d": "2026-03-08", "time": "25:00"})).is_err());
        assert!(call("to_instant", &json!({"d": "2026-03-08", "time": "1:00"})).is_err());
    }

    #[test]
    fn random_input_never_panics() {
        let mut rng = Rng(0xDA7E_0004);
        for _ in 0..10_000 {
            let len = usize::try_from(rng.next() % 17).unwrap();
            let text: String = (0..len)
                .map(|_| {
                    let pick = rng.next();
                    if pick % 3 == 0 {
                        char::from(b"0123456789-T :"[usize::try_from((pick >> 8) % 14).unwrap()])
                    } else {
                        char::from(u8::try_from(0x20 + (pick >> 8) % 95).unwrap())
                    }
                })
                .collect();
            let out = call("parse", &json!({ "input": text }));
            // Always true: the real check is that `call` returned at all (did not panic).
            assert!(out.is_ok() || out.is_err());
        }
    }

    #[test]
    fn round_trip() {
        let mut rng = Rng(0x5EED_DA7E);
        for _ in 0..2_000 {
            let offset = i64::try_from(rng.next() % 3_652_425).unwrap();
            let first = ok_str("parse", &json!({"input": "0000-01-01"}));
            let day = ok_str("add", &json!({"d": first, "months": 0, "days": offset}));
            assert_eq!(ok_str("parse", &json!({ "input": day })), day);
            let basic = day.replace('-', "");
            assert_eq!(ok_str("parse", &json!({ "input": basic })), day);
        }
    }
}
