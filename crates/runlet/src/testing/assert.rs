//! Compares a case's `expect` with the execution envelope and the fixture report.
//!
//! Pure logic: returns the list of [`Mismatch`]es (empty = pass).

use std::mem;

use serde_json::{Map, Value, json};

use super::file::{Expect, MatchMode};
use super::fixtures::{FixtureReport, RecordedRequest};

/// One difference between expectation and outcome.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mismatch {
    /// What differs: `data`, `error`, `effects[1]`, `requests`, `http`, ...
    pub(crate) field: String,
    /// The expected value.
    pub(crate) expected: Value,
    /// The actual value.
    pub(crate) actual: Value,
    /// Optional explanation.
    pub(crate) note: Option<String>,
}

impl Mismatch {
    /// A mismatch without a note.
    fn new(field: impl Into<String>, expected: Value, actual: Value) -> Self {
        Self {
            field: field.into(),
            expected,
            actual,
            note: None,
        }
    }

    /// Adds a note.
    fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }
}

/// Whether `expected` matches `actual` under `mode`.
///
/// Equal: exact JSON equality. Subset: objects need every expected key to match recursively,
/// arrays need the same length and element-wise subset, scalars compare by value. Numbers always
/// compare by value (`1` equals `1.0`).
pub(crate) fn json_matches(expected: &Value, actual: &Value, mode: MatchMode) -> bool {
    match (expected, actual) {
        (Value::Number(left), Value::Number(right)) => {
            left == right
                || matches!((left.as_f64(), right.as_f64()), (Some(lhs), Some(rhs)) if lhs.total_cmp(&rhs).is_eq())
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(want, got)| json_matches(want, got, mode))
        }
        (Value::Object(left), Value::Object(right)) => {
            let sized = mode == MatchMode::Subset || left.len() == right.len();
            sized
                && left.iter().all(|(key, want)| {
                    right
                        .get(key)
                        .is_some_and(|got| json_matches(want, got, mode))
                })
        }
        _ => expected == actual,
    }
}

/// Checks `expect` against the envelope (and fixture report, when the case used fixtures).
/// Empty result = the case passes.
pub(crate) fn check_case(
    expect: &Expect,
    mode: MatchMode,
    envelope: &Value,
    http: Option<&FixtureReport>,
) -> Vec<Mismatch> {
    let mut out = Vec::new();
    let null = Value::Null;
    if let Some(want) = &expect.data {
        let got = envelope.get("data").unwrap_or(&null);
        if !json_matches(want, got, mode) {
            out.push(Mismatch::new("data", want.clone(), got.clone()));
        }
    }
    check_error(expect, envelope, &mut out);
    if let Some(want) = &expect.effects {
        let got = array_of(envelope, "effects", false);
        check_list("effects", want, &got, mode, &mut out);
    }
    if let Some(want) = &expect.logs {
        let got = array_of(envelope, "logs", true);
        check_list("logs", want, &got, mode, &mut out);
    }
    if let Some(want) = &expect.requests {
        check_requests(want, http, &mut out);
    }
    if let Some(report) = http {
        check_http(report, &mut out);
    }
    out
}

/// `error` is always compared as a subset; absent expectation means "no error".
fn check_error(expect: &Expect, envelope: &Value, out: &mut Vec<Mismatch>) {
    let null = Value::Null;
    let got = envelope.get("error").unwrap_or(&null);
    match &expect.error {
        None if !got.is_null() => out.push(
            Mismatch::new("error", Value::Null, got.clone())
                .with_note("unexpected error; add `expect.error` to accept it"),
        ),
        None => {}
        Some(want) if got.is_null() => out
            .push(Mismatch::new("error", want.clone(), Value::Null).with_note("expected an error")),
        Some(want) => {
            if !json_matches(want, got, MatchMode::Subset) {
                out.push(Mismatch::new("error", want.clone(), got.clone()));
            }
        }
    }
}

/// The envelope's array at `key` (logs optionally stripped of `seq` / `offset_us`).
fn array_of(envelope: &Value, key: &str, strip_log_clock: bool) -> Vec<Value> {
    let items = envelope
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !strip_log_clock {
        return items;
    }
    items
        .into_iter()
        .map(|mut item| {
            if let Value::Object(map) = &mut item {
                drop(map.remove("seq"));
                drop(map.remove("offset_us"));
            }
            item
        })
        .collect()
}

/// Same length required, then element-wise; a length mismatch is one mismatch on `field`.
fn check_list(
    field: &str,
    want: &[Value],
    got: &[Value],
    mode: MatchMode,
    out: &mut Vec<Mismatch>,
) {
    if want.len() != got.len() {
        out.push(
            Mismatch::new(
                field,
                Value::Array(want.to_vec()),
                Value::Array(got.to_vec()),
            )
            .with_note(format!(
                "expected {} entries, got {}",
                want.len(),
                got.len()
            )),
        );
        return;
    }
    for (index, (expected, actual)) in want.iter().zip(got).enumerate() {
        if !json_matches(expected, actual, mode) {
            out.push(Mismatch::new(
                format!("{field}[{index}]"),
                expected.clone(),
                actual.clone(),
            ));
        }
    }
}

/// A recorded request as `{method, url, body, headers}`; `body` is `null` when it had none.
fn request_json(request: &RecordedRequest) -> Value {
    let mut map = Map::new();
    drop(map.insert("method".to_owned(), json!(request.method)));
    drop(map.insert("url".to_owned(), json!(request.url)));
    drop(map.insert(
        "body".to_owned(),
        request.body.clone().unwrap_or(Value::Null),
    ));
    drop(map.insert("headers".to_owned(), json!(request.headers)));
    Value::Object(map)
}

/// Lower-cases the keys of a request's `headers` object (header names are case-insensitive).
fn lower_headers(mut request: Value) -> Value {
    if let Some(Value::Object(headers)) = request.get_mut("headers") {
        let lowered: Map<String, Value> = mem::take(headers)
            .into_iter()
            .map(|(name, value)| (name.to_ascii_lowercase(), value))
            .collect();
        *headers = lowered;
    }
    request
}

/// Exact count, in order, each expectation a subset of the recorded request.
fn check_requests(want: &[Value], http: Option<&FixtureReport>, out: &mut Vec<Mismatch>) {
    let Some(report) = http else {
        out.push(
            Mismatch::new("requests", Value::Array(want.to_vec()), Value::Null)
                .with_note("requests cannot be asserted on live cases"),
        );
        return;
    };
    let got: Vec<Value> = report.requests.iter().map(request_json).collect();
    let want_lowered: Vec<Value> = want.iter().cloned().map(lower_headers).collect();
    let got_lowered: Vec<Value> = got.iter().cloned().map(lower_headers).collect();
    if want.len() != got.len() {
        out.push(
            Mismatch::new("requests", Value::Array(want.to_vec()), Value::Array(got)).with_note(
                format!(
                    "expected {} requests, got {}",
                    want.len(),
                    report.requests.len()
                ),
            ),
        );
        return;
    }
    for (index, ((expected, actual), original)) in
        want_lowered.iter().zip(&got_lowered).zip(&got).enumerate()
    {
        if !json_matches(expected, actual, MatchMode::Subset) {
            out.push(Mismatch::new(
                format!("requests[{index}]"),
                want.get(index).cloned().unwrap_or(Value::Null),
                original.clone(),
            ));
        }
    }
}

/// Unmatched requests and fixtures that did not answer exactly `times` requests are failures.
fn check_http(report: &FixtureReport, out: &mut Vec<Mismatch>) {
    for request in &report.unmatched {
        out.push(
            Mismatch::new("http", Value::Null, request_json(request)).with_note(format!(
                "no fixture matches {} {}",
                request.method, request.url
            )),
        );
    }
    for fixture in &report.unused {
        out.push(
            Mismatch::new("http", json!(fixture.index), Value::Null).with_note(format!(
                "http[{}] ({} {}) answered {} of {}",
                fixture.index, fixture.method, fixture.url, fixture.answered, fixture.times
            )),
        );
    }
}
