//! Tests for the fixture transport.

use std::collections::BTreeMap;

use runlet_core::{HttpRequest, HttpTransport};
use serde_json::{Value, json};

use super::file::Fixture;
use super::fixtures::FixtureTransport;

fn fixture(value: Value) -> Fixture {
    serde_json::from_value(value).unwrap()
}

fn get(url: &str) -> (String, BTreeMap<String, String>) {
    (url.to_owned(), BTreeMap::new())
}

fn send(
    transport: &FixtureTransport,
    method: &str,
    url: &str,
    body: &str,
    headers: &BTreeMap<String, String>,
) -> Result<runlet_core::HttpResponse, runlet_core::HttpError> {
    transport.send(&HttpRequest {
        method,
        url,
        body,
        headers,
    })
}

fn simple(method: &str, url: &str, body: &str) -> Fixture {
    fixture(json!({"request": {"method": method, "url": url}, "response": {"body": body}}))
}

#[test]
fn matches_method_and_url() {
    let t = FixtureTransport::new(vec![simple("get", "https://a/x", "ok")]);
    let (url, headers) = get("https://a/x");
    assert!(send(&t, "POST", &url, "", &headers).is_err());
    assert!(send(&t, "GET", "https://a/y", "", &headers).is_err());
    let response = send(&t, "GET", &url, "", &headers).unwrap();
    assert_eq!((response.status, response.body.as_str()), (200, "ok"));
    assert!(t.is_deterministic());
}

#[test]
fn body_matches_regardless_of_key_order() {
    let f = fixture(json!({
        "request": {"method": "POST", "url": "https://a", "body": {"a": 1, "b": 2}},
        "response": {"body": "ok"}
    }));
    let t = FixtureTransport::new(vec![f]);
    let h = BTreeMap::new();
    assert!(send(&t, "POST", "https://a", "", &h).is_err());
    assert!(send(&t, "POST", "https://a", "not json", &h).is_err());
    assert!(send(&t, "POST", "https://a", r#"{"b":2,"a":1}"#, &h).is_ok());
}

#[test]
fn header_subset_case_insensitive() {
    let f = fixture(json!({
        "request": {"method": "GET", "url": "https://a", "headers": {"X-Key": "1"}},
        "response": {}
    }));
    let t = FixtureTransport::new(vec![f]);
    let mut wrong = BTreeMap::new();
    drop(wrong.insert("x-key".to_owned(), "2".to_owned()));
    assert!(send(&t, "GET", "https://a", "", &wrong).is_err());
    let mut ok = BTreeMap::new();
    drop(ok.insert("x-key".to_owned(), "1".to_owned()));
    drop(ok.insert("other".to_owned(), "z".to_owned()));
    assert!(send(&t, "GET", "https://a", "", &ok).is_ok());
}

#[test]
fn times_two_serves_twice_then_no_fixture() {
    let f = fixture(json!({
        "request": {"method": "GET", "url": "https://a"}, "response": {}, "times": 2
    }));
    let t = FixtureTransport::new(vec![f]);
    let h = BTreeMap::new();
    assert!(send(&t, "GET", "https://a", "", &h).is_ok());
    assert!(send(&t, "GET", "https://a", "", &h).is_ok());
    let err = send(&t, "GET", "https://a", "", &h).unwrap_err();
    assert_eq!(err.fault.code, "HTTP_NO_FIXTURE");
}

#[test]
fn first_unused_match_wins() {
    let t = FixtureTransport::new(vec![
        simple("GET", "https://a", "one"),
        simple("GET", "https://a", "two"),
    ]);
    let h = BTreeMap::new();
    assert_eq!(send(&t, "GET", "https://a", "", &h).unwrap().body, "one");
    assert_eq!(send(&t, "GET", "https://a", "", &h).unwrap().body, "two");
}

#[test]
fn no_match_returns_http_no_fixture_and_is_recorded_unmatched() {
    let t = FixtureTransport::new(Vec::new());
    let h = BTreeMap::new();
    let err = send(&t, "GET", "https://a", r#"{"k":1}"#, &h).unwrap_err();
    assert_eq!(err.fault.code, "HTTP_NO_FIXTURE");
    let report = t.finish();
    assert_eq!(report.requests.len(), 1);
    assert_eq!(report.unmatched.len(), 1);
    assert_eq!(report.unmatched[0].body, Some(json!({"k": 1})));
}

#[test]
fn unused_fixture_reported() {
    let t = FixtureTransport::new(vec![
        simple("GET", "https://a", ""),
        simple("GET", "https://b", ""),
    ]);
    drop(send(&t, "GET", "https://b", "", &BTreeMap::new()).unwrap());
    let report = t.finish();
    assert_eq!(report.unused.len(), 1);
    assert_eq!(report.unused[0].index, 0);
    assert_eq!((report.unused[0].answered, report.unused[0].times), (0, 1));
    assert!(report.unmatched.is_empty());
}

#[test]
fn partially_used_fixture_is_unused() {
    let f = fixture(json!({
        "request": {"method": "GET", "url": "https://a"}, "response": {}, "times": 3
    }));
    let t = FixtureTransport::new(vec![f]);
    drop(send(&t, "GET", "https://a", "", &BTreeMap::new()).unwrap());
    let report = t.finish();
    assert_eq!(report.unused.len(), 1);
    let unused = &report.unused[0];
    assert_eq!(
        (
            unused.index,
            unused.answered,
            unused.times,
            unused.url.as_str()
        ),
        (0, 1, 3, "https://a")
    );
}

#[test]
fn fully_used_fixture_is_not_unused() {
    let f = fixture(json!({
        "request": {"method": "GET", "url": "https://a"}, "response": {}, "times": 2
    }));
    let t = FixtureTransport::new(vec![f]);
    let h = BTreeMap::new();
    drop(send(&t, "GET", "https://a", "", &h).unwrap());
    drop(send(&t, "GET", "https://a", "", &h).unwrap());
    assert!(t.finish().unused.is_empty());
}

#[test]
fn body_null_matches_only_bodyless_requests() {
    let f = fixture(json!({
        "request": {"method": "POST", "url": "https://a", "body": null},
        "response": {}, "times": 1
    }));
    let t = FixtureTransport::new(vec![f]);
    let h = BTreeMap::new();
    assert!(send(&t, "POST", "https://a", r#"{"k":1}"#, &h).is_err());
    assert!(send(&t, "POST", "https://a", "null", &h).is_err());
    assert!(send(&t, "POST", "https://a", "", &h).is_ok());
}

#[test]
fn string_body_sent_verbatim_object_body_json_encoded() {
    let t = FixtureTransport::new(vec![
        simple("GET", "https://s", "plain text"),
        fixture(json!({
            "request": {"method": "GET", "url": "https://o"},
            "response": {"status": 201, "body": {"a": [1]}}
        })),
    ]);
    let h = BTreeMap::new();
    assert_eq!(
        send(&t, "GET", "https://s", "", &h).unwrap().body,
        "plain text"
    );
    let response = send(&t, "GET", "https://o", "", &h).unwrap();
    assert_eq!(
        (response.status, response.body.as_str()),
        (201, r#"{"a":[1]}"#)
    );
}
