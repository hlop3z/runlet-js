//! The `business` domain of the `__sys` bridge: business-day math over a caller-supplied calendar,
//! for `add_business_days` / `is_business_day` / `business_days_between` on both `$std.datetime`
//! value types.
//!
//! A calendar is `{weekend?, holidays?}`: `weekend` is 0–6 distinct ISO weekdays (default Sat/Sun)
//! and `holidays` up to [`MAX_HOLIDAYS`] canonical dates. No holiday or weekend data lives in the
//! repo; the caller supplies it. All dates cross the wire as canonical `YYYY-MM-DD` strings.
//!
//! Work is bounded by the caps (design R3): `add` steps at most until `|n|` business days are
//! counted or the supported range ends; `count` never walks the span (full weeks are multiplied).

use jiff::civil::{Date, Weekday};
use serde_json::Value;

use super::date::{canonical, parse_text, supported};
use super::field_str;

/// The largest `|n|` `add_business_days` accepts (mirrored by the JS pre-check in `datetime.js`).
pub(crate) const MAX_BUSINESS_DAYS: i64 = 100_000;

/// The most holidays one calendar may list.
pub(crate) const MAX_HOLIDAYS: usize = 10_000;

/// Error for a weekend that is not a list of distinct ISO weekdays 1–7.
const BAD_WEEKEND: &str = "business calendar: weekend must be distinct ISO weekdays 1-7";

/// Error for a calendar or a span that leaves years 0000..=9999.
const OUT_OF_RANGE: &str = "date out of range (supported: years 0000-9999)";

/// Routes a `business` op.
pub(super) fn business_dispatch(op: &str, payload: &Value) -> Result<Value, String> {
    match op {
        "add" => add(payload),
        "is" => is(payload),
        "count" => count(payload),
        other => Err(format!("unknown business op: '{other}'")),
    }
}

/// A validated business calendar: a weekend mask indexed Monday = 0 and sorted, deduped holidays.
#[derive(Debug)]
struct Calendar {
    /// `true` for each weekend weekday, Monday first.
    weekend: [bool; 7],
    /// Holidays, sorted and deduped for binary search.
    holidays: Vec<Date>,
}

impl Calendar {
    /// Reads `weekend` and `holidays` from the payload (each optional).
    fn from_payload(payload: &Value) -> Result<Self, String> {
        Ok(Self {
            weekend: weekend_mask(payload.get("weekend"))?,
            holidays: holiday_list(payload.get("holidays"))?,
        })
    }

    /// Whether `weekday` is on this calendar's weekend.
    fn is_weekend(&self, weekday: Weekday) -> bool {
        usize::try_from(weekday.to_monday_zero_offset())
            .ok()
            .and_then(|index| self.weekend.get(index))
            .copied()
            .unwrap_or(false)
    }

    /// Whether `date` is neither a weekend day nor a holiday.
    fn is_business(&self, date: Date) -> bool {
        !self.is_weekend(date.weekday()) && self.holidays.binary_search(&date).is_err()
    }
}

/// The weekend mask; absent or `null` means Saturday and Sunday.
fn weekend_mask(value: Option<&Value>) -> Result<[bool; 7], String> {
    let days = match value {
        None | Some(Value::Null) => return Ok([false, false, false, false, false, true, true]),
        Some(Value::Array(days)) => days,
        Some(_) => return Err(BAD_WEEKEND.to_owned()),
    };
    let mut mask = [false; 7];
    for day in days {
        let slot = day
            .as_i64()
            .filter(|iso| (1..=7).contains(iso))
            .and_then(|iso| usize::try_from(iso.saturating_sub(1)).ok())
            .and_then(|index| mask.get_mut(index))
            .ok_or_else(|| BAD_WEEKEND.to_owned())?;
        if *slot {
            return Err(BAD_WEEKEND.to_owned());
        }
        *slot = true;
    }
    if mask.iter().all(|weekend| *weekend) {
        return Err("business calendar: weekend cannot be all 7 days".to_owned());
    }
    Ok(mask)
}

/// The sorted, deduped holidays; absent or `null` means none. Each entry is parsed by the `date`
/// domain's parser, its error prefixed with `business calendar: `.
fn holiday_list(value: Option<&Value>) -> Result<Vec<Date>, String> {
    let entries = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(entries)) => entries,
        Some(_) => return Err("business calendar: holidays must be an array".to_owned()),
    };
    if entries.len() > MAX_HOLIDAYS {
        return Err(format!(
            "business calendar: more than {MAX_HOLIDAYS} holidays"
        ));
    }
    let mut dates = entries
        .iter()
        .map(|entry| {
            let text = entry.as_str().ok_or_else(|| {
                "business calendar: holidays must be dates or date strings".to_owned()
            })?;
            parse_text(text).map_err(|err| format!("business calendar: {err}"))
        })
        .collect::<Result<Vec<Date>, String>>()?;
    dates.sort_unstable();
    dates.dedup();
    Ok(dates)
}

/// Reads and bounds `n`: an integer with `|n|` ≤ [`MAX_BUSINESS_DAYS`].
fn business_n(payload: &Value) -> Result<i64, String> {
    let n = payload
        .get("n")
        .and_then(Value::as_i64)
        .ok_or_else(|| "add_business_days: n must be an integer".to_owned())?;
    if n.unsigned_abs() > MAX_BUSINESS_DAYS.unsigned_abs() {
        return Err(format!(
            "add_business_days: |n| exceeds {MAX_BUSINESS_DAYS}"
        ));
    }
    Ok(n)
}

/// Reads the canonical date in field `key`.
fn field_date(payload: &Value, key: &str) -> Result<Date, String> {
    parse_text(field_str(payload, key)?)
}

/// `add {d, n, weekend?, holidays?}` → the date `n` business days from `d` (signed). Steps one day
/// at a time and counts the days that are business days, so a weekend start moves to the next (or
/// previous) business day and `n = 0` returns `d` unchanged. O(steps · log h).
fn add(payload: &Value) -> Result<Value, String> {
    let n = business_n(payload)?;
    let cal = Calendar::from_payload(payload)?;
    let mut date = field_date(payload, "d")?;
    let mut remaining = n.unsigned_abs();
    while remaining > 0 {
        let next = if n > 0 {
            date.tomorrow()
        } else {
            date.yesterday()
        };
        date = next
            .map_err(|_err| OUT_OF_RANGE.to_owned())
            .and_then(supported)?;
        if cal.is_business(date) {
            remaining = remaining.saturating_sub(1);
        }
    }
    Ok(canonical(date))
}

/// `is {d, weekend?, holidays?}` → whether `d` is a business day.
fn is(payload: &Value) -> Result<Value, String> {
    let cal = Calendar::from_payload(payload)?;
    let date = field_date(payload, "d")?;
    Ok(Value::Bool(cal.is_business(date)))
}

/// `count {a, b, weekend?, holidays?}` → the business days in `[min(a, b), max(a, b))`, negative
/// when `b < a`. Full weeks are multiplied, the < 7-day remainder is walked by weekday, and the
/// non-weekend holidays inside the range (found by binary search in the sorted list) are
/// subtracted, so a count costs O(log h + 7 + holidays-in-range), never the span — plus the
/// O(h log h) calendar build (`Calendar::from_payload` sorts the holidays) on every call.
fn count(payload: &Value) -> Result<Value, String> {
    let cal = Calendar::from_payload(payload)?;
    let first = field_date(payload, "a")?;
    let second = field_date(payload, "b")?;
    let (lo, hi, negative) = if second < first {
        (second, first, true)
    } else {
        (first, second, false)
    };
    let overflow = || OUT_OF_RANGE.to_owned();
    let total = i64::from(lo.until(hi).map_err(|_err| overflow())?.get_days());
    let workdays = cal.weekend.iter().filter(|weekend| !**weekend).count();
    let per_week = i64::try_from(workdays).map_err(|_err| overflow())?;
    let full_weeks = total.checked_div(7).ok_or_else(overflow)?;
    let remainder = total.checked_rem(7).ok_or_else(overflow)?;
    let mut business = full_weeks.checked_mul(per_week).ok_or_else(overflow)?;
    // The remainder starts on `lo`'s weekday: whole weeks never shift the weekday.
    let mut weekday = lo.weekday();
    for _ in 0..remainder {
        if !cal.is_weekend(weekday) {
            business = business.checked_add(1).ok_or_else(overflow)?;
        }
        weekday = weekday.next();
    }
    let start = cal.holidays.partition_point(|holiday| *holiday < lo);
    let end = cal.holidays.partition_point(|holiday| *holiday < hi);
    let in_range = cal.holidays.get(start..end).unwrap_or_default();
    let off = in_range
        .iter()
        .filter(|holiday| !cal.is_weekend(holiday.weekday()))
        .count();
    business = business
        .checked_sub(i64::try_from(off).map_err(|_err| overflow())?)
        .ok_or_else(overflow)?;
    Ok(Value::from(if negative {
        business.checked_neg().ok_or_else(overflow)?
    } else {
        business
    }))
}

#[cfg(test)]
mod tests {
    use super::{MAX_BUSINESS_DAYS, MAX_HOLIDAYS, business_dispatch};
    use crate::sys::date::date_dispatch;
    use serde_json::{Value, json};
    use std::time::Instant;

    fn call(op: &str, payload: &Value) -> Result<Value, String> {
        business_dispatch(op, payload)
    }

    fn add(payload: &Value) -> String {
        call("add", payload).unwrap().as_str().unwrap().to_owned()
    }

    fn count(payload: &Value) -> i64 {
        call("count", payload).unwrap().as_i64().unwrap()
    }

    fn shift(d: &str, days: i64) -> String {
        date_dispatch("add", &json!({"d": d, "months": 0, "days": days}))
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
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
        fn below(&mut self, bound: u64) -> i64 {
            i64::try_from(self.next() % bound).unwrap()
        }
    }

    #[test]
    fn constants_pin_the_documented_caps() {
        assert_eq!(MAX_BUSINESS_DAYS, 100_000, "JS mirrors this cap");
        assert_eq!(MAX_HOLIDAYS, 10_000, "documented cap");
    }

    /// The JS pre-checks in `datetime.js` declare the same caps as Rust (drift in either direction
    /// fails here).
    #[test]
    fn js_caps_mirror_rust() {
        let js = crate::datetime::DATETIME_WRAPPER;
        let days = format!("var MAX_BUSINESS_DAYS = {MAX_BUSINESS_DAYS};");
        let holidays = format!("var MAX_HOLIDAYS = {MAX_HOLIDAYS};");
        assert!(js.contains(&days), "datetime.js must declare `{days}`");
        assert!(
            js.contains(&holidays),
            "datetime.js must declare `{holidays}`"
        );
    }

    #[test]
    fn add_skips_weekend_and_holidays() {
        assert_eq!(add(&json!({"d": "2026-07-10", "n": 1})), "2026-07-13");
        assert_eq!(
            add(&json!({"d": "2026-07-10", "n": 1, "holidays": ["2026-07-13"]})),
            "2026-07-14"
        );
        // Fri/Sat weekend: Thursday + 1 → Sunday.
        assert_eq!(
            add(&json!({"d": "2026-07-09", "n": 1, "weekend": [5, 6]})),
            "2026-07-12"
        );
        // Backward over a weekend and a holiday.
        assert_eq!(
            add(&json!({"d": "2026-07-14", "n": -2, "holidays": ["2026-07-13"]})),
            "2026-07-09"
        );
        // An empty weekend makes every non-holiday day a business day.
        assert_eq!(
            add(&json!({"d": "2026-07-10", "n": 1, "weekend": []})),
            "2026-07-11"
        );
    }

    #[test]
    fn add_from_a_weekend_and_zero() {
        assert_eq!(add(&json!({"d": "2026-07-11", "n": 1})), "2026-07-13");
        assert_eq!(add(&json!({"d": "2026-07-11", "n": -1})), "2026-07-10");
        assert_eq!(add(&json!({"d": "2026-07-11", "n": 0})), "2026-07-11");
        assert_eq!(
            add(&json!({"d": "2026-07-13", "n": 0, "holidays": ["2026-07-13"]})),
            "2026-07-13"
        );
    }

    #[test]
    fn weekend_holiday_does_not_consume_a_day() {
        let plain = add(&json!({"d": "2026-07-10", "n": 1}));
        let with_sat = add(&json!({"d": "2026-07-10", "n": 1, "holidays": ["2026-07-11"]}));
        assert_eq!(plain, with_sat, "a Saturday holiday changes nothing");
        assert_eq!(
            count(&json!({"a": "2026-07-06", "b": "2026-07-13", "holidays": ["2026-07-11"]})),
            5
        );
    }

    #[test]
    fn add_cap_and_range() {
        assert_eq!(
            add(&json!({"d": "2026-07-10", "n": 100_000})),
            "2409-10-30",
            "matches the pinned JS result"
        );
        assert_eq!(
            call("add", &json!({"d": "9999-12-30", "n": 5})),
            Err("date out of range (supported: years 0000-9999)".to_owned())
        );
        assert_eq!(
            call("add", &json!({"d": "0000-01-03", "n": -5})),
            Err("date out of range (supported: years 0000-9999)".to_owned())
        );
    }

    #[test]
    fn is_business_day() {
        let is = |payload: &Value| call("is", payload).unwrap();
        assert_eq!(is(&json!({"d": "2026-07-10"})), json!(true));
        assert_eq!(is(&json!({"d": "2026-07-11"})), json!(false));
        assert_eq!(
            is(&json!({"d": "2026-07-10", "weekend": [5, 6]})),
            json!(false)
        );
        assert_eq!(
            is(&json!({"d": "2026-07-12", "weekend": [5, 6]})),
            json!(true)
        );
        assert_eq!(
            is(&json!({"d": "2026-07-13", "holidays": ["2026-07-13"]})),
            json!(false)
        );
    }

    #[test]
    fn count_is_half_open_and_signed() {
        assert_eq!(count(&json!({"a": "2026-07-06", "b": "2026-07-13"})), 5);
        assert_eq!(count(&json!({"a": "2026-07-13", "b": "2026-07-06"})), -5);
        assert_eq!(count(&json!({"a": "2026-07-06", "b": "2026-07-06"})), 0);
        assert_eq!(count(&json!({"a": "2026-07-10", "b": "2026-07-13"})), 1);
        assert_eq!(count(&json!({"a": "2026-07-11", "b": "2026-07-13"})), 0);
        assert_eq!(
            count(
                &json!({"a": "2026-07-06", "b": "2026-07-13", "holidays": ["2026-07-08", "2026-07-08", "2026-07-13"]})
            ),
            4,
            "duplicates count once; the excluded end is not subtracted"
        );
        assert_eq!(
            count(&json!({"a": "2026-07-06", "b": "2026-07-20", "weekend": [5, 6]})),
            10
        );
    }

    #[test]
    fn count_full_range_is_bounded() {
        let started = Instant::now();
        let total = count(&json!({"a": "0000-01-01", "b": "9999-12-31"}));
        // 3_652_424 days in 0000-01-01..9999-12-31; 0000-01-01 is a Saturday.
        assert_eq!(total, 2_608_874, "business days across the whole range");
        let holidays: Vec<String> = (0..MAX_HOLIDAYS)
            .map(|i| shift("2000-01-03", i64::try_from(i).unwrap()))
            .collect();
        let with = count(&json!({"a": "0000-01-01", "b": "9999-12-31", "holidays": holidays}));
        assert!(with < total, "holidays on weekdays reduce the count");
        assert!(
            started.elapsed().as_millis() < 2_000,
            "count never walks the span: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn rejects_bad_input() {
        let err = |op: &str, payload: Value| call(op, &payload).unwrap_err();
        for n in [json!(1.5), json!("2"), json!(null)] {
            assert_eq!(
                err("add", json!({"d": "2026-07-10", "n": n})),
                "add_business_days: n must be an integer"
            );
        }
        assert_eq!(
            err("add", json!({"d": "2026-07-10"})),
            "add_business_days: n must be an integer"
        );
        for n in [100_001, -100_001, i64::MIN] {
            assert_eq!(
                err("add", json!({"d": "2026-07-10", "n": n})),
                "add_business_days: |n| exceeds 100000"
            );
        }
        let weekend_msg = "business calendar: weekend must be distinct ISO weekdays 1-7";
        for weekend in [
            json!([0]),
            json!([8]),
            json!([6, 6]),
            json!([1.5]),
            json!("6,7"),
            json!([1, 2, 3, 4, 5, 6, 7, 1]),
        ] {
            assert_eq!(
                err("is", json!({"d": "2026-07-10", "weekend": weekend})),
                weekend_msg,
                "{weekend}"
            );
        }
        assert_eq!(
            err(
                "is",
                json!({"d": "2026-07-10", "weekend": [1, 2, 3, 4, 5, 6, 7]})
            ),
            "business calendar: weekend cannot be all 7 days"
        );
        let too_many = vec!["2026-07-13"; MAX_HOLIDAYS + 1];
        assert_eq!(
            err(
                "count",
                json!({"a": "2026-07-06", "b": "2026-07-13", "holidays": too_many})
            ),
            "business calendar: more than 10000 holidays"
        );
        let exactly = vec!["2026-07-13"; MAX_HOLIDAYS];
        assert!(
            call(
                "count",
                &json!({"a": "2026-07-06", "b": "2026-07-13", "holidays": exactly})
            )
            .is_ok()
        );
        assert_eq!(
            err("is", json!({"d": "2026-07-10", "holidays": ["2026-02-30"]})),
            "business calendar: date: cannot parse '2026-02-30' (expected YYYY-MM-DD)"
        );
        assert_eq!(
            err(
                "is",
                json!({"d": "2026-07-10", "holidays": ["2026-07-13T00:00:00Z"]})
            ),
            "business calendar: date: expected a calendar date (YYYY-MM-DD), got a date-time"
        );
        assert!(
            err("is", json!({"d": "2026-07-10", "holidays": [5]}))
                .starts_with("business calendar: ")
        );
        assert!(
            err("is", json!({"d": "2026-07-10", "holidays": "2026-07-13"}))
                .starts_with("business calendar: ")
        );
        assert!(err("nope", json!({})).starts_with("unknown business op"));
    }

    #[test]
    fn add_count_agree() {
        let mut rng = Rng(0xB05D_A750);
        let started = Instant::now();
        for _ in 0..2_000 {
            let weekend: Vec<i64> = (1..=7).filter(|_| rng.next() % 4 == 0).take(6).collect();
            let base = shift("1900-01-01", rng.below(73_000));
            let holidays: Vec<String> = (0..rng.below(200))
                .map(|_| shift(&base, rng.below(6_000) - 3_000))
                .collect();
            let cal = json!({"weekend": weekend, "holidays": holidays});
            // Start on a business day: step forward until one is found.
            let mut start = base;
            while call(
                "is",
                &json!({"d": start, "weekend": cal["weekend"], "holidays": cal["holidays"]}),
            )
            .unwrap()
                != json!(true)
            {
                start = shift(&start, 1);
            }
            let n = rng.below(4_001) - 2_000;
            let end = add(
                &json!({"d": start, "n": n, "weekend": cal["weekend"], "holidays": cal["holidays"]}),
            );
            let back = count(
                &json!({"a": start, "b": end, "weekend": cal["weekend"], "holidays": cal["holidays"]}),
            );
            assert_eq!(back, n, "start {start} n {n} end {end} cal {cal}");
        }
        eprintln!("add_count_agree: 2000 cases in {:?}", started.elapsed());
    }
}
