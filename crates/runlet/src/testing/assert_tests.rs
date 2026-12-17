//! Tests for the assertion module.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::assert::{Mismatch, check_case, json_matches};
use super::file::{Expect, MatchMode};
use super::fixtures::{FixtureReport, RecordedRequest, UnusedFixture};

fn expect(value: Value) -> Expect {
    serde_json::from_value(value).unwrap()
}

fn env(data: Value, error: Value) -> Value {
    json!({"data": data, "error": error, "effects": [], "logs": [], "meta": {}})
}

fn fields(mismatches: &[Mismatch]) -> Vec<&str> {
    mismatches.iter().map(|m| m.field.as_str()).collect()
}

fn request(method: &str, url: &str, body: Option<Value>) -> RecordedRequest {
    RecordedRequest {
        method: method.to_owned(),
        url: url.to_owned(),
        body,
        headers: BTreeMap::from([("X-Trace".to_owned(), "abc".to_owned())]),
    }
}

fn report(requests: Vec<RecordedRequest>) -> FixtureReport {
    FixtureReport {
        requests,
        unmatched: vec![],
        unused: vec![],
    }
}

#[test]
fn equal_vs_subset_on_nested_objects() {
    let want = json!({"a": {"b": 1}});
    let got = json!({"a": {"b": 1, "c": 2}, "d": 3});
    assert!(!json_matches(&want, &got, MatchMode::Equal));
    assert!(json_matches(&want, &got, MatchMode::Subset));
    assert!(json_matches(&got, &got, MatchMode::Equal));
}

#[test]
fn subset_array_length_mismatch_fails() {
    assert!(!json_matches(
        &json!([1]),
        &json!([1, 2]),
        MatchMode::Subset
    ));
    assert!(json_matches(
        &json!([{"a": 1}]),
        &json!([{"a": 1, "b": 2}]),
        MatchMode::Subset
    ));
}

#[test]
fn numbers_compare_by_value() {
    assert!(json_matches(&json!(1), &json!(1.0), MatchMode::Equal));
    assert!(!json_matches(&json!(1), &json!(2.0), MatchMode::Equal));
}

#[test]
fn data_null_is_checked() {
    let want = expect(json!({"data": null}));
    assert!(
        check_case(
            &want,
            MatchMode::Equal,
            &env(Value::Null, Value::Null),
            None
        )
        .is_empty()
    );
    let found = check_case(&want, MatchMode::Equal, &env(json!(1), Value::Null), None);
    assert_eq!(fields(&found), ["data"]);
}

#[test]
fn error_is_always_subset() {
    let want = expect(json!({"error": {"code": "OUT_OF_STOCK"}}));
    let got = env(
        Value::Null,
        json!({"code": "OUT_OF_STOCK", "message": "no", "type": "x"}),
    );
    assert!(check_case(&want, MatchMode::Equal, &got, None).is_empty());
    let system = env(
        Value::Null,
        json!({"code": "TIMEOUT", "type": "system", "message": "slow"}),
    );
    let timeout = expect(json!({"error": {"code": "TIMEOUT"}}));
    assert!(check_case(&timeout, MatchMode::Equal, &system, None).is_empty());
}

#[test]
fn missing_expect_error_with_error_is_one_mismatch() {
    let want = expect(json!({"data": 1}));
    let got = env(json!(1), json!({"code": "X"}));
    let found = check_case(&want, MatchMode::Equal, &got, None);
    assert_eq!(fields(&found), ["error"]);
}

#[test]
fn expect_error_with_null_error_is_mismatch() {
    let want = expect(json!({"error": {"code": "X"}}));
    let found = check_case(
        &want,
        MatchMode::Equal,
        &env(Value::Null, Value::Null),
        None,
    );
    assert_eq!(fields(&found), ["error"]);
}

#[test]
fn effects_are_checked_per_element() {
    let want = expect(json!({"data": null, "effects": [{"kind": "a"}, {"kind": "b"}]}));
    let mut got = env(Value::Null, Value::Null);
    got["effects"] = json!([{"kind": "a"}, {"kind": "c"}]);
    let found = check_case(&want, MatchMode::Equal, &got, None);
    assert_eq!(fields(&found), ["effects[1]"]);
    got["effects"] = json!([{"kind": "a"}]);
    let found = check_case(&want, MatchMode::Equal, &got, None);
    assert_eq!(fields(&found), ["effects"]);
}

#[test]
fn logs_ignore_seq_and_offset() {
    let want = expect(json!({"data": null, "logs": [{"level": "info", "message": "hi"}]}));
    let mut got = env(Value::Null, Value::Null);
    got["logs"] = json!([{"level": "info", "message": "hi", "seq": 0, "offset_us": 5}]);
    assert!(check_case(&want, MatchMode::Equal, &got, None).is_empty());
}

#[test]
fn requests_order_matters_and_headers_are_case_insensitive() {
    let report = report(vec![
        request("GET", "https://a/1", None),
        request("POST", "https://a/2", Some(json!({"k": 1}))),
    ]);
    let ok = expect(json!({"data": null, "requests": [
        {"method": "GET", "url": "https://a/1", "headers": {"x-trace": "abc"}},
        {"method": "POST", "url": "https://a/2", "body": {"k": 1}}]}));
    let envelope = env(Value::Null, Value::Null);
    assert!(check_case(&ok, MatchMode::Equal, &envelope, Some(&report)).is_empty());
    let swapped = expect(json!({"data": null, "requests": [
        {"method": "POST", "url": "https://a/2"}, {"method": "GET", "url": "https://a/1"}]}));
    let found = check_case(&swapped, MatchMode::Equal, &envelope, Some(&report));
    assert_eq!(fields(&found), ["requests[0]", "requests[1]"]);
    let count = expect(json!({"data": null, "requests": [{"method": "GET"}]}));
    let found = check_case(&count, MatchMode::Equal, &envelope, Some(&report));
    assert_eq!(fields(&found), ["requests"]);
}

#[test]
fn requests_without_fixtures_is_a_mismatch() {
    let want = expect(json!({"data": null, "requests": []}));
    let found = check_case(
        &want,
        MatchMode::Equal,
        &env(Value::Null, Value::Null),
        None,
    );
    assert_eq!(fields(&found), ["requests"]);
    assert_eq!(
        found.first().and_then(|m| m.note.as_deref()),
        Some("requests cannot be asserted on live cases")
    );
}

#[test]
fn unmatched_and_unused_produce_http_mismatches() {
    let want = expect(json!({"data": null}));
    let mut rep = report(vec![request("GET", "https://a/x", None)]);
    rep.unmatched = rep.requests.clone();
    rep.unused = vec![UnusedFixture {
        index: 2,
        method: "GET".to_owned(),
        url: "https://a/z".to_owned(),
        answered: 1,
        times: 3,
    }];
    let found = check_case(
        &want,
        MatchMode::Equal,
        &env(Value::Null, Value::Null),
        Some(&rep),
    );
    assert_eq!(fields(&found), ["http", "http"]);
    let notes: Vec<_> = found.iter().filter_map(|m| m.note.clone()).collect();
    assert!(notes.first().is_some_and(|n| n.contains("GET https://a/x")));
    assert!(
        notes
            .get(1)
            .is_some_and(|n| n == "http[2] (GET https://a/z) answered 1 of 3")
    );
}

#[test]
fn requests_body_null_matches_bodyless_request() {
    let report = report(vec![
        request("GET", "https://a/1", None),
        request("POST", "https://a/2", Some(json!({"k": 1}))),
    ]);
    let envelope = env(Value::Null, Value::Null);
    let ok = expect(json!({"data": null, "requests": [
        {"method": "GET", "body": null}, {"method": "POST", "body": {"k": 1}}]}));
    assert!(check_case(&ok, MatchMode::Equal, &envelope, Some(&report)).is_empty());
    let bad = expect(json!({"data": null, "requests": [
        {"method": "GET"}, {"method": "POST", "body": null}]}));
    let found = check_case(&bad, MatchMode::Equal, &envelope, Some(&report));
    assert_eq!(fields(&found), ["requests[1]"]);
}

#[test]
fn zero_requests_expectation_passes_with_empty_report() {
    let want = expect(json!({"data": null, "requests": []}));
    let rep = report(vec![]);
    let envelope = env(Value::Null, Value::Null);
    assert!(check_case(&want, MatchMode::Equal, &envelope, Some(&rep)).is_empty());
}
