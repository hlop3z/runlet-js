//! ISO 8601 duration strings for `add`/`sub` (`$std.datetime`): `P1Y2M3W4DT5H6M7.5S` and a leading
//! `-`. Parsed with jiff's Temporal (ISO 8601) span parser — never the friendly format — then
//! folded into the same `{months, days, fixed_ms}` triple the `add` ops take.

use jiff::Span;
use jiff::fmt::temporal::SpanParser;
use serde_json::{Value, json};

use super::field_str;

/// Routes a `duration` op. Only `parse {text}` exists.
pub(super) fn duration_dispatch(op: &str, payload: &Value) -> Result<Value, String> {
    match op {
        "parse" => parse(payload),
        other => Err(format!("unknown duration op: '{other}'")),
    }
}

/// Error text for text that is not an ISO 8601 duration.
fn invalid(text: &str) -> String {
    format!("invalid ISO 8601 duration '{text}'")
}

/// Error text for a duration whose folded components exceed i64.
fn overflow() -> String {
    "duration is out of range".to_owned()
}

/// `parse {text}` → `{months, days, fixed_ms}` (years folded into months, weeks into days).
fn parse(payload: &Value) -> Result<Value, String> {
    let text = field_str(payload, "text")?;
    let span: Span = SpanParser::new()
        .parse_span(text)
        .map_err(|_err| invalid(text))?;
    if span.is_zero() && !has_digit(text) {
        return Err(invalid(text));
    }
    if span.get_microseconds() != 0 || span.get_nanoseconds() != 0 {
        return Err("duration finer than milliseconds".to_owned());
    }
    let months = i64::from(span.get_years())
        .checked_mul(12)
        .and_then(|total| total.checked_add(i64::from(span.get_months())))
        .ok_or_else(overflow)?;
    let days = i64::from(span.get_weeks())
        .checked_mul(7)
        .and_then(|total| total.checked_add(i64::from(span.get_days())))
        .ok_or_else(overflow)?;
    let fixed_ms = i64::from(span.get_hours())
        .checked_mul(60)
        .and_then(|total| total.checked_add(span.get_minutes()))
        .and_then(|total| total.checked_mul(60))
        .and_then(|total| total.checked_add(span.get_seconds()))
        .and_then(|total| total.checked_mul(1000))
        .and_then(|total| total.checked_add(span.get_milliseconds()))
        .ok_or_else(overflow)?;
    Ok(json!({ "months": months, "days": days, "fixed_ms": fixed_ms }))
}

/// True when the text carries at least one numeric component (so `P0D` is a valid zero duration,
/// while a bare `P`/`PT` is not — jiff may accept those as zero).
fn has_digit(text: &str) -> bool {
    text.bytes().any(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::duration_dispatch;
    use serde_json::{Value, json};

    fn parse(text: &str) -> Result<Value, String> {
        duration_dispatch("parse", &json!({ "text": text }))
    }

    #[test]
    fn full_duration_folds_units() {
        assert_eq!(
            parse("P1Y2M3W4DT5H6M7.5S"),
            Ok(json!({"months": 14, "days": 25, "fixed_ms": 18_367_500}))
        );
    }

    #[test]
    fn negative_and_fractional_seconds() {
        assert_eq!(
            parse("-P1D"),
            Ok(json!({"months": 0, "days": -1, "fixed_ms": 0}))
        );
        assert_eq!(parse("PT0.5S").unwrap()["fixed_ms"], json!(500));
        assert_eq!(parse("P0D").unwrap()["days"], json!(0));
    }

    #[test]
    fn rejects_invalid() {
        for bad in [
            "P",
            "PT",
            "P1.5D",
            "PT0.0001S",
            "1 month",
            "P1M ",
            "",
            "P1M2Y",
            "p",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(
            parse("PT0.0001S")
                .unwrap_err()
                .contains("finer than milliseconds")
        );
        assert!(
            parse("P")
                .unwrap_err()
                .contains("invalid ISO 8601 duration")
        );
    }

    /// Pins jiff's ISO 8601 span-parser leniency (documented in docs/10-datetime.md, Durations), so
    /// a jiff upgrade that widens or narrows the accepted forms fails here instead of silently.
    #[test]
    fn pinned_parser_leniency() {
        let triple = |months: i64, days: i64, fixed_ms: i64| {
            Ok(json!({"months": months, "days": days, "fixed_ms": fixed_ms}))
        };
        assert_eq!(parse("p1d"), triple(0, 1, 0), "lowercase designators");
        assert_eq!(parse("PT0,5S"), triple(0, 0, 500), "comma decimal sign");
        assert_eq!(parse("P1W2D"), triple(0, 9, 0), "weeks mixed with days");
        assert_eq!(
            parse("PT1.5H"),
            triple(0, 0, 5_400_000),
            "fraction on hours"
        );
        for bad in ["PT1.5H30M", "1h 30m"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn huge_components_error_not_panic() {
        for text in [
            "P99999999999Y",
            "PT99999999999999999999H",
            "P9999999999999W",
            "PT999999999999999H",
        ] {
            assert!(parse(text).is_err(), "{text}");
        }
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
    fn random_input_never_panics() {
        let mut rng = Rng(0xD0AA_0007);
        let alphabet = b"PTYMWDHS0123456789.,-+ ";
        for _ in 0..10_000 {
            let len = usize::try_from(rng.next() % 19).unwrap();
            let text: String = (0..len)
                .map(|_| {
                    let pick = rng.next();
                    if pick % 4 == 0 {
                        char::from(u8::try_from(0x20 + (pick >> 8) % 95).unwrap())
                    } else {
                        let at = usize::try_from((pick >> 8) % 23).unwrap();
                        char::from(alphabet[at])
                    }
                })
                .collect();
            let out = parse(&text);
            // Always true: the real check is that `parse` returned at all (did not panic).
            assert!(out.is_ok() || out.is_err());
        }
    }
}
