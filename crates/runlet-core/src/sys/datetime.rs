//! The `datetime` domain of the `__sys` bridge: calendar/timezone math for the `$std.datetime`
//! value-util (see the section notes below).

use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use jiff::civil::{Date, DateTime, Time};
use jiff::fmt::temporal::{Pieces, PiecesOffset, TimeZoneAnnotationKind};
use jiff::tz::{self, AmbiguousOffset, Offset, TimeZone};
use jiff::{SignedDuration, Span, Timestamp, Unit, ZonedDateTime};
use regex::{Captures, Regex};
use serde_json::Value;

use super::{field_i64, field_str};

/// Milliseconds in one second.
const MILLIS_PER_SECOND: i64 = 1000;
/// Seconds in one minute.
const SECONDS_PER_MINUTE: u64 = 60;
/// Seconds in one hour.
const SECONDS_PER_HOUR: u64 = 3600;
/// Seconds in one day.
const SECONDS_PER_DAY: u64 = 86_400;

// -- datetime ---------------------------------------------------------------
//
// Serves the top-level `datetime` value-util (`js/datetime.js`). The JS side holds the immutable
// value (a UTC epoch-millis instant + an optional IANA zone for a *view*); this domain does the
// jiff calendar/timezone math. Ops take `ms` (the canonical instant) and, where the answer is
// zone-dependent (components, boundaries, formatting), an optional IANA `zone` (UTC when absent).
// The canonical instant is never changed by a zone — only the interpretation is.
//
// Standards profile (see docs/10-datetime.md): input is RFC 3339, its RFC 9557 `[zone]` extension,
// or ISO 8601 complete calendar dates/date-times in basic or extended format; output is always
// RFC 3339 (+ RFC 9557 suffix for a zoned view), so every output parses back to the same value.
//
// Range: exactly RFC 3339's — years 0000..=9999 — in UTC and in every zoned view, **including**
// `9999-12-31T23:59:59.999Z`, the ubiquitous "no end date" sentinel in enterprise data. jiff's
// `Timestamp` stops ~2h short of that (it reserves room for any offset), so instants are handled as
// UTC `civil::DateTime`s offset from the Unix epoch, and `Timestamp` is only used to look up a
// zone's offset (see `offset_at`). Precision is milliseconds; finer fractions truncate.

/// The Unix epoch as a UTC civil datetime — the origin for epoch-millis ↔ civil conversion.
const EPOCH: DateTime = DateTime::constant(1970, 1, 1, 0, 0, 0, 0);

/// The first representable civil datetime (RFC 3339's lower bound).
const MIN_CIVIL: DateTime = DateTime::constant(0, 1, 1, 0, 0, 0, 0);

/// The last representable civil datetime (RFC 3339's upper bound, at millisecond precision).
const MAX_CIVIL: DateTime = DateTime::constant(9999, 12, 31, 23, 59, 59, 999_000_000);

/// Nanoseconds in one millisecond.
const NANOS_PER_MILLI: i32 = 1_000_000;

/// Digits of fractional second jiff accepts (nanoseconds); longer RFC 3339 fractions truncate.
const MAX_FRACTION_DIGITS: usize = 9;

/// Error for an instant outside the supported range.
const OUT_OF_RANGE: &str = "timestamp out of range (supported: years 0000-9999)";

/// Error for a date/time part that does not fit (or is invalid for) the calendar.
const PARTS_OUT_OF_RANGE: &str = "date parts are out of range";

/// Routes a `datetime` op.
pub(super) fn datetime_dispatch(op: &str, payload: &Value) -> Result<Value, String> {
    match op {
        "now" => Ok(Value::from(now_millis()?)),
        "parse" => datetime_parse(payload),
        "from" => datetime_from(payload),
        "add" => datetime_add(payload),
        "parts" => datetime_parts(payload),
        "start_of" => datetime_boundary(payload, false),
        "end_of" => datetime_boundary(payload, true),
        "iso" => datetime_iso(payload),
        "format" => datetime_format(payload),
        "diff" => datetime_diff(payload),
        "diff_span" => datetime_diff_span(payload),
        other => Err(format!("unknown datetime op: '{other}'")),
    }
}

/// Current wall-clock instant as epoch milliseconds. The **only** ambient-clock reader in this
/// domain — removed (not stubbed) under `Profile::Deterministic`: the lazy `datetime` builder
/// constructs the variant with `datetime.now` deleted (see `engine::build_unit_sources`), and the
/// `__sys` bridge itself refuses the op under that profile (see `sys::dispatch`).
fn now_millis() -> Result<i64, String> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("system clock error: {err}"))?;
    i64::try_from(elapsed.as_millis()).map_err(|err| format!("timestamp overflow: {err}"))
}

/// Parses the `input` field (ISO string, date-only, or epoch millis) → `{ms, zone}`, where `zone` is
/// the IANA name from an RFC 9557 suffix (the value then carries that zoned view) or `null`.
fn datetime_parse(payload: &Value) -> Result<Value, String> {
    let input = payload
        .get("input")
        .ok_or_else(|| "missing 'input'".to_owned())?;
    let (ms, zone) = parse_input(input)?;
    Ok(serde_json::json!({ "ms": ms, "zone": zone }))
}

/// Resolves a JSON value (string or number) to epoch milliseconds plus an optional view zone.
fn parse_input(input: &Value) -> Result<(i64, Option<String>), String> {
    match input {
        Value::Number(num) => {
            let ms = num
                .as_i64()
                .ok_or_else(|| "epoch millis must be an integer".to_owned())?;
            utc_civil(ms).map(|_dt| (ms, None))
        }
        Value::String(text) => parse_date_str(text),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => {
            Err("datetime input must be an ISO string or epoch millis".to_owned())
        }
    }
}

/// The accepted string profile, as anchored patterns over ASCII digits:
/// - date — ISO 8601 complete calendar date, extended (`2026-07-10`) or basic (`20260710`); read
///   as midnight UTC (ISO week and ordinal dates are handled first, by
///   `date::week_or_ordinal_date`);
/// - extended date-time — RFC 3339 `date-time` (separator `T`/`t`/space, `Z`/`z`/`±HH:MM`), plus
///   ISO 8601's `,` decimal sign and `±HH` offset, plus RFC 9557 `[...]` suffixes;
/// - basic date-time — ISO 8601 basic format throughout (`20260710T133000Z`, `±HHMM`/`±HH`).
///
/// Mixed basic/extended strings (forbidden by ISO 8601), reduced precision (`2026-07`, `13:30`),
/// expanded years, week/ordinal date-times and offset-less date-times all fail to match. These patterns
/// only gate and capture text: jiff parses and validates every value (see `parse_canonical`).
const DATE_PATTERN: &str = concat!(
    "^(?P<y>[0-9]{4})",
    "(?:-(?P<mo>[0-9]{2})-(?P<d>[0-9]{2})|(?P<bmo>[0-9]{2})(?P<bd>[0-9]{2}))$",
);

/// Extended-format date-time; see [`DATE_PATTERN`].
const EXTENDED_PATTERN: &str = concat!(
    "^(?P<y>[0-9]{4})-(?P<mo>[0-9]{2})-(?P<d>[0-9]{2})",
    "[Tt ](?P<h>[0-9]{2}):(?P<mi>[0-9]{2}):(?P<s>[0-9]{2})(?:[.,](?P<f>[0-9]+))?",
    "(?:(?P<z>[Zz])|(?P<sign>[+-])(?P<oh>[0-9]{2})(?::(?P<om>[0-9]{2}))?)",
    r"(?P<sfx>(?:\[[^\[\]]+\])*)$",
);

/// Basic-format date-time; see [`DATE_PATTERN`].
const BASIC_PATTERN: &str = concat!(
    "^(?P<y>[0-9]{4})(?P<mo>[0-9]{2})(?P<d>[0-9]{2})",
    "[Tt](?P<h>[0-9]{2})(?P<mi>[0-9]{2})(?P<s>[0-9]{2})(?:[.,](?P<f>[0-9]+))?",
    "(?:(?P<z>[Zz])|(?P<sign>[+-])(?P<oh>[0-9]{2})(?P<om>[0-9]{2})?)$",
);

/// The compiled profile patterns (date, extended, basic), or `None` if any failed to compile —
/// then every string is rejected (fail closed; `datetime_profile_tests::patterns_compile` guards).
fn profile_patterns() -> Option<&'static [Regex; 3]> {
    static PATTERNS: OnceLock<Option<[Regex; 3]>> = OnceLock::new();
    PATTERNS
        .get_or_init(|| {
            Some([
                Regex::new(DATE_PATTERN).ok()?,
                Regex::new(EXTENDED_PATTERN).ok()?,
                Regex::new(BASIC_PATTERN).ok()?,
            ])
        })
        .as_ref()
}

/// Parses a datetime string per the profile above → epoch millis + optional RFC 9557 view zone.
/// Locale-formatted strings (e.g. `07/10/2026`) are deliberately **not** guessed.
fn parse_date_str(text: &str) -> Result<(i64, Option<String>), String> {
    let cannot = || format!("cannot parse date: '{text}'");
    let trimmed = text.trim();
    if let Some(parsed) = super::date::week_or_ordinal_date(trimmed, cannot) {
        let ms = civil_ms(parsed?.to_datetime(Time::midnight()))?;
        return Ok((ms, None));
    }
    let [date, extended, basic] = profile_patterns().ok_or_else(cannot)?;
    if let Some(caps) = date.captures(trimmed) {
        let ms = canonical_date(&caps)
            .and_then(|canonical| Pieces::parse(&canonical).ok().map(|pieces| pieces.date()))
            .and_then(|day| civil_ms(day.to_datetime(Time::midnight())).ok())
            .ok_or_else(cannot)?;
        return Ok((ms, None));
    }
    let canonical = extended
        .captures(trimmed)
        .or_else(|| basic.captures(trimmed))
        .and_then(|caps| canonical_date_time(&caps))
        .ok_or_else(cannot)?;
    parse_canonical(&canonical, &cannot)
}

/// Rebuilds a captured extended or basic date as `YYYY-MM-DD` (pure reshaping of digits).
fn canonical_date(caps: &Captures<'_>) -> Option<String> {
    let month = caps.name("mo").or_else(|| caps.name("bmo"))?;
    let day = caps.name("d").or_else(|| caps.name("bd"))?;
    Some(format!(
        "{}-{}-{}",
        caps.name("y")?.as_str(),
        month.as_str(),
        day.as_str()
    ))
}

/// Rebuilds captured date-time text as canonical RFC 3339/9557 (`YYYY-MM-DDTHH:MM:SS[.f]` then `Z`
/// or `±HH:MM`, then any suffix). Pure reshaping of the captured digits — no value is interpreted.
fn canonical_date_time(caps: &Captures<'_>) -> Option<String> {
    let offset = match caps.name("sign") {
        Some(sign) => {
            let minutes = caps.name("om").map_or("00", |om| om.as_str());
            format!("{}{}:{minutes}", sign.as_str(), caps.name("oh")?.as_str())
        }
        None => "Z".to_owned(),
    };
    let fraction = caps.name("f").map_or_else(String::new, |digits| {
        let all = digits.as_str();
        format!(".{}", all.get(..MAX_FRACTION_DIGITS).unwrap_or(all))
    });
    let suffix = caps.name("sfx").map_or("", |sfx| sfx.as_str());
    Some(format!(
        "{}-{}-{}T{}:{}:{}{fraction}{offset}{suffix}",
        caps.name("y")?.as_str(),
        caps.name("mo")?.as_str(),
        caps.name("d")?.as_str(),
        caps.name("h")?.as_str(),
        caps.name("mi")?.as_str(),
        caps.name("s")?.as_str(),
    ))
}

/// Parses a canonical RFC 3339/9557 string. jiff's Temporal parser does **all** value parsing and
/// validation (calendar dates, hour/minute/second ranges, offsets, `:60` → `:59`, RFC 9557 suffix
/// syntax, rejecting unknown critical `[!...]` tags); the pieces are combined without going through
/// `Timestamp`, so the whole range is accepted. Sub-millisecond fractions truncate toward the past.
///
/// RFC 9557 zone suffix: the zone becomes the value's view. It is held to the strict reading of the
/// RFC — a numeric offset that disagrees with the zone at that instant is rejected, critical or not
/// — except that `Z`/`-00:00` mean "local offset unknown", so the zone alone decides the view.
/// Numeric-offset suffixes (`[+08:45]`) are rejected: a view is always an IANA zone.
fn parse_canonical(
    canonical: &str,
    cannot: &dyn Fn() -> String,
) -> Result<(i64, Option<String>), String> {
    let pieces = Pieces::parse(canonical).map_err(|_err| cannot())?;
    let local = pieces.date().to_datetime(pieces.time().ok_or_else(cannot)?);
    let piece_offset = pieces.offset().ok_or_else(cannot)?;
    let offset = piece_offset.to_numeric_offset();
    // The instant is computed only once the offset that applies is known (see the zone branch).
    let instant_at = |applied: Offset| {
        local
            .checked_sub(SignedDuration::from_secs(i64::from(applied.seconds())))
            .map_err(|_err| cannot())
            .and_then(|utc| civil_ms(utc).map_err(|_err| cannot()))
    };
    let Some(annotation) = pieces.time_zone_annotation() else {
        return Ok((instant_at(offset)?, None));
    };
    let TimeZoneAnnotationKind::Named(annotated) = annotation.kind() else {
        return Err(format!(
            "{}: numeric-offset zone suffixes are not supported; use an IANA zone name",
            cannot()
        ));
    };
    let name = annotated.as_str();
    let tz = parse_zone(name)?;
    if is_unknown_local_offset(piece_offset) {
        // The instant is stated outright; the zone only decides the view.
        let ms = instant_at(offset)?;
        let _: (DateTime, Offset) = local_at(ms, &tz)?;
        return Ok((ms, Some(name.to_owned())));
    }
    let exact = zone_offset_matching(&tz, local, offset).ok_or_else(|| {
        format!(
            "{}: offset {} does not match zone '{name}' at that local time",
            cannot(),
            rfc3339_offset(offset.seconds()),
        )
    })?;
    let zoned_ms = instant_at(exact)?;
    let _: (DateTime, Offset) = local_at(zoned_ms, &tz)?;
    Ok((zoned_ms, Some(name.to_owned())))
}

/// The offset `tz` can have at wall-clock `local` that the string's `offset` denotes: equal to it,
/// or — for historic local-mean-time offsets with seconds, which RFC 3339 cannot express — equal
/// to it once rounded to the minute the way [`rfc3339_offset`] renders it (Temporal's rule). The
/// zone's exact offset is returned so the instant round-trips exactly. `None` → inconsistent
/// (including a local time that falls in a gap, which no offset of the zone can produce).
fn zone_offset_matching(tz: &TimeZone, local: DateTime, offset: Offset) -> Option<Offset> {
    let candidates = match tz.to_ambiguous_timestamp(local).offset() {
        AmbiguousOffset::Unambiguous { offset: only } => [Some(only), None],
        AmbiguousOffset::Fold { before, after } => [Some(before), Some(after)],
        AmbiguousOffset::Gap { .. } => [None, None],
    };
    candidates.into_iter().flatten().find(|candidate| {
        *candidate == offset
            || rounded_offset_minutes(candidate.seconds()).checked_mul(60) == Some(offset.seconds())
    })
}

/// RFC 3339 §4.3 / RFC 9557 §2: `Z` and `-00:00` state the UTC instant while leaving the local
/// offset unknown, so they never conflict with a zone suffix.
fn is_unknown_local_offset(offset: PiecesOffset) -> bool {
    match offset {
        PiecesOffset::Zulu => true,
        PiecesOffset::Numeric(numeric) => numeric.offset() == Offset::UTC && numeric.is_negative(),
        // Any offset form a future jiff adds is treated as known — the strict side.
        _ => false,
    }
}

/// Builds an instant from `{parts:{year,month,day,hour?,minute?,second?,millisecond?}, zone?}`,
/// interpreting the parts in `zone` (UTC when absent) → epoch milliseconds.
fn datetime_from(payload: &Value) -> Result<Value, String> {
    let parts = payload
        .get("parts")
        .ok_or_else(|| "missing 'parts'".to_owned())?;
    let year = in_range(part_i64(parts, "year", 0)?)?;
    let month = in_range(part_u32(parts, "month", 1)?)?;
    let day = in_range(part_u32(parts, "day", 1)?)?;
    let hour = in_range(part_u32(parts, "hour", 0)?)?;
    let minute = in_range(part_u32(parts, "minute", 0)?)?;
    let second = in_range(part_u32(parts, "second", 0)?)?;
    let nanos = in_range::<i32, _>(part_u32(parts, "millisecond", 0)?)?
        .checked_mul(NANOS_PER_MILLI)
        .ok_or_else(|| PARTS_OUT_OF_RANGE.to_owned())?;
    let date = Date::new(year, month, day).map_err(|_err| PARTS_OUT_OF_RANGE.to_owned())?;
    let time =
        Time::new(hour, minute, second, nanos).map_err(|_err| PARTS_OUT_OF_RANGE.to_owned())?;
    let tz = resolve_zone(payload)?;
    Ok(Value::from(from_local(
        &tz,
        date.to_datetime(time),
        Gap::Reject,
    )?))
}

/// Narrows a date/time part to the width jiff's constructors take.
fn in_range<T: TryFrom<S>, S>(value: S) -> Result<T, String> {
    T::try_from(value).map_err(|_err| PARTS_OUT_OF_RANGE.to_owned())
}

/// Reads an optional integer `key` from a parts object, defaulting when absent.
fn part_i64(parts: &Value, key: &str, default: i64) -> Result<i64, String> {
    parts.get(key).map_or(Ok(default), |val| {
        val.as_i64()
            .ok_or_else(|| format!("'{key}' must be an integer"))
    })
}

/// Reads an optional non-negative integer `key` as a `u32`, defaulting when absent.
fn part_u32(parts: &Value, key: &str, default: u32) -> Result<u32, String> {
    parts.get(key).map_or(Ok(default), |val| {
        val.as_i64()
            .and_then(|num| u32::try_from(num).ok())
            .ok_or_else(|| format!("'{key}' must be a non-negative integer"))
    })
}

/// Shifts `{ms, zone?}` by `months` and `days` on the view's **local calendar** (wall-clock time
/// kept; months first, end-of-month-clamped: Jan 31 + 1 month → Feb 28/29), then by `fixed_ms` of
/// exact elapsed time — the ISO 8601 / RFC 5545 duration semantics Temporal's `ZonedDateTime.add`
/// implements. A calendar result that lands in a DST gap moves forward by the gap; one in a fold
/// takes the earlier instant (RFC 5545 / Temporal "compatible"). Without a zone the calendar is
/// UTC's. `months` carries years (`years*12 + months`), `days` carries weeks; all signed. Overflow
/// or leaving the supported range → error.
fn datetime_add(payload: &Value) -> Result<Value, String> {
    let ms = field_i64(payload, "ms")?;
    let months = field_i64(payload, "months")?;
    let days = field_i64(payload, "days")?;
    let fixed_ms = field_i64(payload, "fixed_ms")?;
    let calendar_ms = if months == 0 && days == 0 {
        // No calendar step: never re-resolve the wall clock (a fold's later instant must stay put).
        ms
    } else {
        let tz = resolve_zone(payload)?;
        let (local, _offset) = local_at(ms, &tz)?;
        let span = Span::new()
            .try_months(months)
            .map_err(|_err| "month arithmetic overflow".to_owned())?
            .try_days(days)
            .map_err(|_err| "day arithmetic overflow".to_owned())?;
        let shifted = local
            .checked_add(span)
            .map_err(|_err| "datetime arithmetic overflow".to_owned())?;
        from_local(&tz, shifted, Gap::MoveForward)
            .map_err(|_err| "datetime arithmetic overflow".to_owned())?
    };
    let out = calendar_ms
        .checked_add(fixed_ms)
        .ok_or_else(|| "datetime arithmetic overflow".to_owned())?;
    // Confirm the result stays representable so downstream formatting can't fail.
    let _: DateTime = utc_civil(out).map_err(|_err| "datetime arithmetic overflow".to_owned())?;
    Ok(Value::from(out))
}

/// What to do when a local wall-clock time falls in a DST gap (does not exist in the zone).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Gap {
    /// Fail — the caller named a time that does not exist (`from`).
    Reject,
    /// Read it with the pre-transition offset, i.e. move forward by the gap (arithmetic results).
    MoveForward,
}

/// Returns the full calendar-component bundle for a `ms` instant, resolved in the optional `zone`
/// (UTC when absent): components, ISO weekday/week, quarter, day-of-year, days-in-month.
fn datetime_parts(payload: &Value) -> Result<Value, String> {
    let (local, _offset) = local_at(field_i64(payload, "ms")?, &resolve_zone(payload)?)?;
    let iso = local.iso_week_date();
    Ok(serde_json::json!({
        "year": local.year(),
        "month": local.month(),
        "day": local.day(),
        "hour": local.hour(),
        "minute": local.minute(),
        "second": local.second(),
        "millisecond": local.millisecond(),
        "weekday": local.weekday().to_monday_one_offset(),
        "quarter": quarter_of(local.month())?,
        "day_of_year": local.day_of_year(),
        "iso_week": { "week": iso.week(), "week_year": iso.year() },
        "days_in_month": local.days_in_month(),
    }))
}

/// The calendar quarter (1–4) of a month (1–12).
pub(super) fn quarter_of(month: i8) -> Result<i8, String> {
    month
        .checked_sub(1)
        .and_then(|zero_based| zero_based.checked_div(3))
        .and_then(|qtr| qtr.checked_add(1))
        .ok_or_else(|| "quarter computation overflow".to_owned())
}

/// Returns the period boundary (`start`/`end`) for `{ms, unit, zone?}` as epoch millis, computed
/// in the optional `zone` (UTC when absent). `unit` ∈ `day|week|month|quarter|year`.
fn datetime_boundary(payload: &Value, end: bool) -> Result<Value, String> {
    let unit = field_str(payload, "unit")?;
    let tz = resolve_zone(payload)?;
    let (local, _offset) = local_at(field_i64(payload, "ms")?, &tz)?;
    let target = boundary_date(local.date(), unit, end)?;
    let time = if end {
        Time::new(23, 59, 59, 999_000_000)
    } else {
        Ok(Time::midnight())
    }
    .map_err(|_err| "invalid boundary time".to_owned())?;
    Ok(Value::from(from_local(
        &tz,
        target.to_datetime(time),
        Gap::Reject,
    )?))
}

/// The boundary calendar date for `unit` (start, or end when `end`), given the local date.
pub(super) fn boundary_date(date: Date, unit: &str, end: bool) -> Result<Date, String> {
    match unit {
        "day" => Ok(date),
        "week" => week_boundary(date, end),
        "month" => Ok(if end {
            date.last_of_month()
        } else {
            date.first_of_month()
        }),
        "quarter" => quarter_boundary(date, end),
        "year" => Ok(if end {
            date.last_of_year()
        } else {
            date.first_of_year()
        }),
        other => Err(format!("unknown boundary unit: '{other}'")),
    }
}

/// Monday of `date`'s ISO week, or the following Sunday when `end`.
fn week_boundary(date: Date, end: bool) -> Result<Date, String> {
    let back = i64::from(date.weekday().to_monday_zero_offset());
    let forward = if end { 6 } else { 0 };
    date.checked_sub(Span::new().days(back))
        .and_then(|monday| monday.checked_add(Span::new().days(forward)))
        .map_err(|_err| "week boundary out of range".to_owned())
}

/// The first (or last, when `end`) day of `date`'s calendar quarter.
fn quarter_boundary(date: Date, end: bool) -> Result<Date, String> {
    let first_month = quarter_of(date.month())?
        .checked_sub(1)
        .and_then(|zero_based| zero_based.checked_mul(3))
        .and_then(|mon| mon.checked_add(1))
        .ok_or_else(|| "quarter boundary out of range".to_owned())?;
    let month = if end {
        first_month
            .checked_add(2)
            .ok_or_else(|| "quarter boundary out of range".to_owned())?
    } else {
        first_month
    };
    let anchored = Date::new(date.year(), month, 1)
        .map_err(|_err| "quarter boundary out of range".to_owned())?;
    Ok(if end {
        anchored.last_of_month()
    } else {
        anchored
    })
}

/// Formats a `ms` instant as RFC 3339 — `Z` in UTC (no `zone`); for a zone, its offset plus the
/// RFC 9557 `[zone]` suffix, so the view survives a round trip through `parse`. Fractional seconds
/// appear only when non-zero, as 3 digits. The range guarantees a 4-digit year.
fn datetime_iso(payload: &Value) -> Result<Value, String> {
    let ms = field_i64(payload, "ms")?;
    let zone = payload.get("zone").and_then(Value::as_str);
    let tz = zone.map_or(Ok(TimeZone::UTC), parse_zone)?;
    let (local, utc_offset) = local_at(ms, &tz)?;
    let offset = zone.map_or_else(
        || "Z".to_owned(),
        |name| format!("{}[{name}]", rfc3339_offset(utc_offset.seconds())),
    );
    let millis = local.millisecond();
    let fraction = if millis == 0 {
        String::new()
    } else {
        format!(".{millis:03}")
    };
    Ok(Value::String(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{fraction}{offset}",
        local.year(),
        local.month(),
        local.day(),
        local.hour(),
        local.minute(),
        local.second(),
    )))
}

/// Renders a UTC offset as `±HH:MM`, rounding any sub-minute remainder (historic LMT offsets,
/// which RFC 3339 cannot express) to the nearest minute, half away from zero.
fn rfc3339_offset(seconds: i32) -> String {
    let minutes = rounded_offset_minutes(seconds);
    let sign = if minutes < 0 { '-' } else { '+' };
    let magnitude = minutes.unsigned_abs();
    format!("{sign}{:02}:{:02}", magnitude / 60, magnitude % 60)
}

/// A UTC offset in whole minutes, rounded half away from zero (`+00:09:21` → `+9`).
fn rounded_offset_minutes(seconds: i32) -> i32 {
    let magnitude =
        i32::try_from(seconds.unsigned_abs().saturating_add(30) / 60).unwrap_or(i32::MAX);
    if seconds < 0 {
        magnitude.saturating_neg()
    } else {
        magnitude
    }
}

/// Formats `{ms, pattern, zone?}` with a locale-neutral numeric token dialect (`YYYY MM DD HH mm ss
/// SSS YY`). Any other character is a literal — no locale-language month/day names are produced.
fn datetime_format(payload: &Value) -> Result<Value, String> {
    let (local, _offset) = local_at(field_i64(payload, "ms")?, &resolve_zone(payload)?)?;
    let pattern = field_str(payload, "pattern")?;
    Ok(Value::String(render_pattern(pattern, &local)))
}

/// Substitutes the numeric field tokens in `pattern` with zero-padded values from `local`,
/// greedily matching the longest token first; unmatched characters pass through verbatim.
pub(super) fn render_pattern(pattern: &str, local: &DateTime) -> String {
    let year = local.year();
    let two_digit_year = year.rem_euclid(100);
    let tokens: [(&str, String); 8] = [
        ("YYYY", format!("{year:04}")),
        ("SSS", format!("{:03}", local.millisecond())),
        ("YY", format!("{two_digit_year:02}")),
        ("MM", format!("{:02}", local.month())),
        ("DD", format!("{:02}", local.day())),
        ("HH", format!("{:02}", local.hour())),
        ("mm", format!("{:02}", local.minute())),
        ("ss", format!("{:02}", local.second())),
    ];
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern;
    'scan: while !rest.is_empty() {
        for (token, value) in &tokens {
            if let Some(tail) = rest.strip_prefix(token) {
                out.push_str(value);
                rest = tail;
                continue 'scan;
            }
        }
        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            out.push(ch);
            rest = chars.as_str();
        }
    }
    out
}

/// Computes `a - b` and breaks the gap into days/hours/minutes/seconds.
fn datetime_diff(payload: &Value) -> Result<Value, String> {
    let first = field_i64(payload, "a")?;
    let second = field_i64(payload, "b")?;
    let total_ms = first
        .checked_sub(second)
        .ok_or_else(|| "datetime diff overflow".to_owned())?;
    let total_seconds = total_ms
        .checked_div(MILLIS_PER_SECOND)
        .ok_or_else(|| "timestamp overflow".to_owned())?;
    let (days, hours, minutes, seconds) = split_duration(total_seconds.unsigned_abs())?;
    Ok(serde_json::json!({
        "total_ms": total_ms,
        "total_seconds": total_seconds,
        "days": days,
        "hours": hours,
        "minutes": minutes,
        "seconds": seconds,
    }))
}

/// The largest units `diff_span` accepts, by their `SpanUnit` names. A date takes the first four.
const SPAN_UNITS: [(&str, Unit); 8] = [
    ("years", Unit::Year),
    ("months", Unit::Month),
    ("weeks", Unit::Week),
    ("days", Unit::Day),
    ("hours", Unit::Hour),
    ("minutes", Unit::Minute),
    ("seconds", Unit::Second),
    ("ms", Unit::Millisecond),
];

/// The jiff unit for `diff_span`'s `largest` field, among the first `allowed` of [`SPAN_UNITS`].
pub(super) fn span_largest(payload: &Value, allowed: usize) -> Result<Unit, String> {
    let name = field_str(payload, "largest")?;
    SPAN_UNITS
        .iter()
        .take(allowed)
        .find(|(known, _unit)| *known == name)
        .map(|(_known, unit)| *unit)
        .ok_or_else(|| format!("diff_span: unknown unit '{name}'"))
}

/// `diff_span {a, b, zone?, largest}` → the span `a − b` from jiff `until`, on the calendar of
/// `zone` (Temporal `ZonedDateTime.until`: calendar units on the wall clock, the rest exact, with
/// the same gap/fold resolution as `add`), so `add(b, span) == a`. Without a zone the calendar is
/// UTC's, computed on civil UTC datetimes so the whole range (up to the 9999 sentinel) works.
fn datetime_diff_span(payload: &Value) -> Result<Value, String> {
    let first = field_i64(payload, "a")?;
    let second = field_i64(payload, "b")?;
    let largest = span_largest(payload, SPAN_UNITS.len())?;
    let span = match payload.get("zone").and_then(Value::as_str) {
        None => utc_civil(second)?
            .until((largest, utc_civil(first)?))
            .map_err(|_err| OUT_OF_RANGE.to_owned())?,
        Some(name) => {
            let tz = parse_zone(name)?;
            zoned(second, &tz)?
                .until((largest, &zoned(first, &tz)?))
                .map_err(|_err| ZONED_OUT_OF_RANGE.to_owned())?
        }
    };
    span_json(&span)
}

/// Error for a zoned difference that needs an instant past jiff's `Timestamp::MAX` (~26 h before
/// the end of 9999); the intermediate steps of `until` can reach up to a day further than the
/// operands, so the last few days of 9999 may fail. Never clamped.
const ZONED_OUT_OF_RANGE: &str =
    "timestamp out of range for a zoned view (the last days of year 9999 are not supported)";

/// Instant `ms` viewed in `tz`, or [`ZONED_OUT_OF_RANGE`] past jiff's `Timestamp` range.
fn zoned(ms: i64, tz: &TimeZone) -> Result<ZonedDateTime, String> {
    let _: (DateTime, Offset) = local_at(ms, tz)?;
    Timestamp::from_millisecond(ms)
        .map(|instant| instant.to_zoned_datetime(tz.clone()))
        .map_err(|_err| ZONED_OUT_OF_RANGE.to_owned())
}

/// The wire form of a span: every field signed (`sign` is -1, 0 or 1), plus its ISO 8601 `iso`.
/// Spans come from millisecond instants, so there are no micro- or nanoseconds.
pub(super) fn span_json(span: &Span) -> Result<Value, String> {
    Ok(serde_json::json!({
        "sign": span.signum(),
        "years": span.get_years(),
        "months": span.get_months(),
        "weeks": span.get_weeks(),
        "days": span.get_days(),
        "hours": span.get_hours(),
        "minutes": span.get_minutes(),
        "seconds": span.get_seconds(),
        "ms": span.get_milliseconds(),
        "iso": span_iso(span)?,
    }))
}

/// ISO 8601 duration text for a span: `PT0S` when zero, a leading `-` when negative, and the
/// milliseconds as a fraction of the seconds (`PT1.5S`) — the form the `duration` parser reads.
fn span_iso(span: &Span) -> Result<String, String> {
    if span.is_zero() {
        return Ok("PT0S".to_owned());
    }
    let total_ms = span
        .get_seconds()
        .unsigned_abs()
        .checked_mul(1000)
        .and_then(|ms| ms.checked_add(span.get_milliseconds().unsigned_abs()))
        .ok_or_else(|| "duration is out of range".to_owned())?;
    let (secs, millis) = divmod(total_ms, 1000)?;
    let seconds = if millis == 0 {
        format!("{secs}")
    } else {
        let fraction = format!("{millis:03}");
        format!("{secs}.{}", fraction.trim_end_matches('0'))
    };
    let component = |value: u64, designator: char| {
        if value == 0 {
            String::new()
        } else {
            format!("{value}{designator}")
        }
    };
    let date_part = [
        component(u64::from(span.get_years().unsigned_abs()), 'Y'),
        component(u64::from(span.get_months().unsigned_abs()), 'M'),
        component(u64::from(span.get_weeks().unsigned_abs()), 'W'),
        component(u64::from(span.get_days().unsigned_abs()), 'D'),
    ]
    .concat();
    let time_part = [
        component(u64::from(span.get_hours().unsigned_abs()), 'H'),
        component(span.get_minutes().unsigned_abs(), 'M'),
        if total_ms == 0 {
            String::new()
        } else {
            format!("{seconds}S")
        },
    ]
    .concat();
    let sign = if span.is_negative() { "-" } else { "" };
    let time = if time_part.is_empty() { "" } else { "T" };
    Ok(format!("{sign}P{date_part}{time}{time_part}"))
}

/// Epoch millis → the UTC civil datetime, erroring outside the civil range.
fn utc_civil(ms: i64) -> Result<DateTime, String> {
    EPOCH
        .checked_add(SignedDuration::from_millis(ms))
        .map_err(|_err| OUT_OF_RANGE.to_owned())
        .and_then(supported)
}

/// Passes `civil` through when it lies within the supported range (years 0000..=9999).
fn supported(civil: DateTime) -> Result<DateTime, String> {
    if (MIN_CIVIL..=MAX_CIVIL).contains(&civil) {
        Ok(civil)
    } else {
        Err(OUT_OF_RANGE.to_owned())
    }
}

/// A UTC civil datetime → epoch millis, flooring any sub-millisecond part (toward the past, so
/// pre-1970 instants round the same way as post-1970 ones) **before** the range check, so the last
/// millisecond of 9999 with extra fraction digits is still in range.
fn civil_ms(utc: DateTime) -> Result<i64, String> {
    let ms = EPOCH
        .duration_until(utc)
        .as_nanos()
        .checked_div_euclid(i128::from(NANOS_PER_MILLI))
        .and_then(|floored| i64::try_from(floored).ok())
        .ok_or_else(|| OUT_OF_RANGE.to_owned())?;
    utc_civil(ms).map(|_dt| ms)
}

/// The local civil datetime and UTC offset of instant `ms` in `tz`.
pub(super) fn local_at(ms: i64, tz: &TimeZone) -> Result<(DateTime, Offset), String> {
    let offset = offset_at(tz, ms)?;
    let local = utc_civil(ms)?
        .checked_add(SignedDuration::from_secs(i64::from(offset.seconds())))
        .map_err(|_err| OUT_OF_RANGE.to_owned())
        .and_then(supported)?;
    Ok((local, offset))
}

/// The UTC offset `tz` observes at instant `ms`. jiff's `Timestamp` (needed for the lookup) stops
/// ~2h inside the civil range, so the lookup instant is clamped into it. The clamp only bites in
/// the first/last hours of years -9999/9999, where no zone has a transition (DST rules never fire
/// on Dec 30–31 or Jan 1–2), so the offset is unchanged.
fn offset_at(tz: &TimeZone, ms: i64) -> Result<Offset, String> {
    let probe = ms.clamp(
        Timestamp::MIN.as_millisecond(),
        Timestamp::MAX.as_millisecond(),
    );
    Timestamp::from_millisecond(probe)
        .map(|instant| tz.to_offset(instant))
        .map_err(|_err| OUT_OF_RANGE.to_owned())
}

/// Resolves the optional IANA `zone` field to a timezone (UTC when absent). Unknown name → error.
pub(super) fn resolve_zone(payload: &Value) -> Result<TimeZone, String> {
    payload
        .get("zone")
        .and_then(Value::as_str)
        .map_or(Ok(TimeZone::UTC), parse_zone)
}

/// Parses an IANA timezone name against the compiled-in tzdb (never the host's zoneinfo, so results
/// don't depend on the machine). Names are **case-sensitive**: the name is kept on the value and
/// flows into outputs, and downstream consumers (Java `ZoneId`, Python `zoneinfo` on Linux) reject
/// a mis-cased name — so `asia/tokyo` fails here with a hint instead of failing there.
pub(super) fn parse_zone(name: &str) -> Result<TimeZone, String> {
    let tz = TimeZone::get(name).map_err(|_err| format!("unknown timezone: '{name}'"))?;
    if is_known_zone_name(name) {
        Ok(tz)
    } else {
        Err(tz.iana_name().map_or_else(
            || format!("unknown timezone: '{name}'"),
            |canonical| format!("unknown timezone: '{name}' (did you mean '{canonical}'?)"),
        ))
    }
}

/// True when `name` is spelled exactly (case included) as an entry of the compiled-in tzdb.
fn is_known_zone_name(name: &str) -> bool {
    static NAMES: OnceLock<HashSet<String>> = OnceLock::new();
    NAMES
        .get_or_init(|| {
            tz::db()
                .available()
                .map(|entry| entry.to_string())
                .collect()
        })
        .contains(name)
}

/// Localizes a civil datetime into `tz` and returns its epoch millis. A fold (DST fall-back)
/// takes the earlier instant; a gap (a local time that does not exist) follows `gap`.
pub(super) fn from_local(tz: &TimeZone, local: DateTime, gap: Gap) -> Result<i64, String> {
    let offset = match tz.to_ambiguous_timestamp(supported(local)?).offset() {
        AmbiguousOffset::Unambiguous { offset } => offset,
        // The pre-transition offset is the larger one on a fall-back, i.e. the earlier instant; on
        // a spring-forward it is the smaller one, which reads the missing time as later.
        AmbiguousOffset::Fold { before, .. } => before,
        AmbiguousOffset::Gap { before, .. } if gap == Gap::MoveForward => before,
        AmbiguousOffset::Gap { .. } => {
            return Err("local time does not exist in the given zone".to_owned());
        }
    };
    let utc = local
        .checked_sub(SignedDuration::from_secs(i64::from(offset.seconds())))
        .map_err(|_err| OUT_OF_RANGE.to_owned())?;
    civil_ms(utc)
}

/// Breaks an absolute second count into (days, hours, minutes, seconds).
fn split_duration(total_seconds: u64) -> Result<(u64, u64, u64, u64), String> {
    let (days, after_days) = divmod(total_seconds, SECONDS_PER_DAY)?;
    let (hours, after_hours) = divmod(after_days, SECONDS_PER_HOUR)?;
    let (minutes, seconds) = divmod(after_hours, SECONDS_PER_MINUTE)?;
    Ok((days, hours, minutes, seconds))
}

/// Checked `(value / unit, value % unit)`.
fn divmod(value: u64, unit: u64) -> Result<(u64, u64), String> {
    let quot = value
        .checked_div(unit)
        .ok_or_else(|| "duration overflow".to_owned())?;
    let rem = value
        .checked_rem(unit)
        .ok_or_else(|| "duration overflow".to_owned())?;
    Ok((quot, rem))
}

#[cfg(test)]
mod datetime_profile_tests {
    //! Property tests for the `datetime` domain, driven through `datetime_dispatch` directly: the
    //! central guarantee is that **every string `iso` emits parses back to the same value** — the
    //! same instant, and for a zoned view the same zone — across the whole supported range, many
    //! zones (half-hour, 45-minute, 30-minute-DST, negative-DST, +14/-11, historic LMT), and every
    //! DST transition of a year.

    use super::{datetime_dispatch, profile_patterns};
    use crate::sys::date::date_dispatch;
    use crate::sys::duration::duration_dispatch;
    use serde_json::{Value, json};

    /// `0000-01-01T00:00:00Z`.
    const MIN_MS: i64 = -62_167_219_200_000;
    /// `9999-12-31T23:59:59.999Z`.
    const MAX_MS: i64 = 253_402_300_799_999;
    /// One day of milliseconds — zoned views within this of an edge may leave the range.
    const DAY_MS: i64 = 86_400_000;

    /// Seeded pairs per round-trip property test.
    const PAIRS: usize = 2_000;

    const ZONES: [&str; 16] = [
        "UTC",
        "Asia/Tokyo",
        "America/New_York",
        "Europe/Paris",
        "Europe/London",
        "Europe/Dublin",
        "Australia/Lord_Howe",
        "Asia/Kolkata",
        "Asia/Kathmandu",
        "America/St_Johns",
        "Pacific/Chatham",
        "Pacific/Kiritimati",
        "Pacific/Pago_Pago",
        "Africa/Casablanca",
        "America/Sao_Paulo",
        "Antarctica/Troll",
    ];

    fn iso(ms: i64, zone: Option<&str>) -> Result<String, String> {
        let payload = match zone {
            Some(name) => json!({ "ms": ms, "zone": name }),
            None => json!({ "ms": ms }),
        };
        datetime_dispatch("iso", &payload).map(|out| out.as_str().unwrap().to_owned())
    }

    fn parse(text: &str) -> Result<(i64, Option<String>), String> {
        let out = datetime_dispatch("parse", &json!({ "input": text }))?;
        let zone = match &out["zone"] {
            Value::String(name) => Some(name.clone()),
            _ => None,
        };
        Ok((out["ms"].as_i64().unwrap(), zone))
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
        fn instant(&mut self) -> i64 {
            let span = u64::try_from(MAX_MS - MIN_MS + 1).unwrap();
            MIN_MS + i64::try_from(self.next() % span).unwrap()
        }
    }

    /// Asserts the round-trip guarantee for one instant: UTC output, its ISO 8601 basic-format
    /// rewrite, and every zone's RFC 9557 output (and its suffix-less RFC 3339 prefix, where the
    /// offset has no seconds) all parse back exactly.
    fn assert_round_trips(ms: i64) {
        let utc = iso(ms, None).unwrap();
        assert_eq!(parse(&utc), Ok((ms, None)), "UTC {utc}");
        let basic = utc.replace(['-', ':'], "");
        assert_eq!(parse(&basic), Ok((ms, None)), "basic {basic}");
        for zone in ZONES {
            match iso(ms, Some(zone)) {
                Ok(text) => {
                    assert_eq!(parse(&text), Ok((ms, Some(zone.to_owned()))), "{text}");
                }
                Err(err) => assert!(
                    (ms < MIN_MS + DAY_MS || ms > MAX_MS - DAY_MS) && err.contains("out of range"),
                    "{ms} in {zone}: {err}"
                ),
            }
        }
    }

    #[test]
    fn patterns_compile() {
        assert!(profile_patterns().is_some());
    }

    #[test]
    fn edges_round_trip() {
        for ms in [MIN_MS, MIN_MS + 1, -1, 0, 1, MAX_MS - 1, MAX_MS] {
            assert_round_trips(ms);
        }
        assert!(iso(MIN_MS - 1, None).is_err() && iso(MAX_MS + 1, None).is_err());
    }

    #[test]
    fn random_instants_round_trip() {
        let mut rng = Rng(0x5EED_DA7E);
        for _ in 0..4_000 {
            assert_round_trips(rng.instant());
        }
    }

    /// Every half hour of 2026 (both DST transitions everywhere, including both occurrences of each
    /// fold) plus every 15 minutes across Europe/Paris's pre-1911 LMT era boundary.
    #[test]
    fn dst_and_lmt_transitions_round_trip() {
        let start_2026 = 1_767_225_600_000_i64;
        for step in 0..17_520_i64 {
            assert_round_trips(start_2026 + step * 1_800_000);
        }
        let paris_1911 = -1_855_958_901_000_i64; // 1911-03-11 (LMT → WET), ± 2 days
        for step in -192..192_i64 {
            assert_round_trips(paris_1911 + step * 900_000);
        }
    }

    /// Largest units the round-trip property covers (calendar and clock).
    const ROUND_TRIP_UNITS: [&str; 4] = ["years", "months", "days", "hours"];

    /// `b + a.diff_span(b).iso` through the dispatch functions: diff, parse the ISO 8601 output,
    /// add it to `b` on the same zone's calendar. `Err` carries the failing step's message.
    fn diff_then_add(a: i64, b: i64, zone: Option<&str>, largest: &str) -> Result<i64, String> {
        let mut payload = json!({ "a": a, "b": b, "largest": largest });
        if let Some(name) = zone {
            payload["zone"] = json!(name);
        }
        let span = datetime_dispatch("diff_span", &payload)?;
        let sign = span["sign"].as_i64().unwrap();
        assert_eq!(sign, (a - b).signum(), "sign of {span}");
        let iso = span["iso"].as_str().unwrap();
        let dur = duration_dispatch("parse", &json!({ "text": iso }))
            .map_err(|err| format!("{iso}: {err}"))?;
        let mut add = json!({
            "ms": b,
            "months": dur["months"],
            "days": dur["days"],
            "fixed_ms": dur["fixed_ms"],
        });
        if let Some(name) = zone {
            add["zone"] = json!(name);
        }
        datetime_dispatch("add", &add).map(|out| out.as_i64().unwrap())
    }

    /// Pairs: far apart (anywhere in range), near each other (within ~400 days, so month ends and
    /// leap days matter), and within a few days around 2026 (every zone's DST transitions).
    fn random_pair(rng: &mut Rng) -> (i64, i64) {
        let a = rng.instant();
        let near = |rng: &mut Rng, from: i64, reach: u64| {
            let off = i64::try_from(rng.next() % (2 * reach + 1)).unwrap()
                - i64::try_from(reach).unwrap();
            (from + off).clamp(MIN_MS, MAX_MS)
        };
        match rng.next() % 3 {
            0 => (a, rng.instant()),
            1 => (a, near(rng, a, 400 * u64::try_from(DAY_MS).unwrap())),
            _ => {
                let start_2026 = 1_767_225_600_000_i64;
                let year_ms = 365 * u64::try_from(DAY_MS).unwrap();
                let anchor = start_2026 + i64::try_from(rng.next() % year_ms).unwrap();
                let first = near(rng, anchor, 3 * u64::try_from(DAY_MS).unwrap());
                (first, near(rng, anchor, 3 * u64::try_from(DAY_MS).unwrap()))
            }
        }
    }

    /// R7: `b.add(a.diff_span(b, u).iso) == a` on the receiver's calendar, for UTC and every zone.
    #[test]
    fn diff_span_round_trips() {
        let mut rng = Rng(0xD1FF_5BA7);
        for _ in 0..PAIRS {
            let (a, b) = random_pair(&mut rng);
            for largest in ROUND_TRIP_UNITS {
                assert_eq!(
                    diff_then_add(a, b, None, largest),
                    Ok(a),
                    "{a} - {b} UTC {largest}"
                );
                for zone in ZONES {
                    match diff_then_add(a, b, Some(zone), largest) {
                        Ok(out) => assert_eq!(out, a, "{a} - {b} in {zone} by {largest}"),
                        Err(err) => assert!(
                            [a, b]
                                .iter()
                                .any(|ms| *ms < MIN_MS + DAY_MS || *ms > MAX_MS - 4 * DAY_MS)
                                && err.contains("out of range"),
                            "{a} - {b} in {zone} by {largest}: {err}"
                        ),
                    }
                }
            }
        }
    }

    /// The same property for calendar dates: `b.add(a.diff_span(b, u).iso) == a`.
    #[test]
    fn date_diff_span_round_trips() {
        let mut rng = Rng(0xDA7E_D1FF);
        let day = |n: u64| {
            date_dispatch(
                "add",
                &json!({"d": "0000-01-01", "months": 0, "days": n % 3_652_425}),
            )
            .unwrap()
        };
        for _ in 0..PAIRS {
            let first = rng.next();
            let second = if rng.next() % 2 == 0 {
                rng.next()
            } else {
                first.wrapping_add(rng.next() % 800)
            };
            let (a, b) = (day(first), day(second));
            for largest in ["years", "months", "weeks", "days"] {
                let span =
                    date_dispatch("diff_span", &json!({ "a": a, "b": b, "largest": largest }))
                        .unwrap();
                let iso = span["iso"].as_str().unwrap();
                let dur = duration_dispatch("parse", &json!({ "text": iso })).unwrap();
                assert_eq!(dur["fixed_ms"], json!(0), "{iso}");
                let back = date_dispatch(
                    "add",
                    &json!({"d": b, "months": dur["months"], "days": dur["days"]}),
                );
                assert_eq!(back, Ok(a.clone()), "{a} - {b} by {largest}: {iso}");
            }
        }
    }

    /// Pinned values of the ISO 8601 output: zero, sign, fractional seconds, unit rejections.
    #[test]
    fn diff_span_iso_output() {
        let span = |a: i64, b: i64, largest: &str| {
            datetime_dispatch("diff_span", &json!({ "a": a, "b": b, "largest": largest }))
        };
        assert_eq!(span(5, 5, "days").unwrap()["iso"], json!("PT0S"));
        assert_eq!(span(5, 5, "days").unwrap()["sign"], json!(0));
        assert_eq!(span(1_500, 0, "days").unwrap()["iso"], json!("PT1.5S"));
        assert_eq!(span(0, 1_500, "ms").unwrap()["iso"], json!("-PT1.5S"));
        assert_eq!(span(0, 1_500, "ms").unwrap()["ms"], json!(-1_500));
        assert_eq!(
            span(90_061_001, 0, "days").unwrap()["iso"],
            json!("P1DT1H1M1.001S")
        );
        assert_eq!(
            span(0, 0, "fortnights"),
            Err("diff_span: unknown unit 'fortnights'".to_owned())
        );
        let date = |largest: &str| {
            date_dispatch(
                "diff_span",
                &json!({"a": "2026-07-10", "b": "2026-07-08", "largest": largest}),
            )
        };
        assert_eq!(date("days").unwrap()["iso"], json!("P2D"));
        assert_eq!(
            date("hours"),
            Err("diff_span: unknown unit 'hours'".to_owned())
        );
        // The whole range, at the end-of-time sentinel too (no zone: the civil UTC calendar).
        assert_eq!(
            span(MAX_MS, MIN_MS, "years").unwrap()["iso"],
            json!("P9999Y11M30DT23H59M59.999S")
        );
        // A zoned view near jiff's `Timestamp::MAX` (~26 h before the sentinel) is an error, not a
        // clamp; a few days inside it works.
        let zoned = |a: i64| {
            datetime_dispatch(
                "diff_span",
                &json!({"a": a, "b": 0, "zone": "America/New_York", "largest": "years"}),
            )
        };
        let ts_max = jiff::Timestamp::MAX.as_millisecond();
        let err = zoned(MAX_MS).unwrap_err();
        assert!(err.contains("out of range for a zoned view"), "{err}");
        assert!(zoned(ts_max + 1).is_err());
        assert!(zoned(ts_max - 3 * DAY_MS).is_ok());
    }
}
