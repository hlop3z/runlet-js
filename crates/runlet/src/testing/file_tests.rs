//! Tests for the test-file format, loader and discovery.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::json;

use super::file::{CASE_FIELDS, CaseProfile, MatchMode, discover, key_for};

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// Creates a unique empty temp dir.
fn temp_dir() -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("runlet-file-tests-{}-{n}", std::process::id()));
    drop(fs::remove_dir_all(&dir));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(dir: &Path, rel: &str, text: &str) {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Loads a single file `a.json` with `text` and returns the discover result.
fn load_one(text: &str) -> Result<Vec<super::file::LoadedFile>, super::file::FileError> {
    let dir = temp_dir();
    write(&dir, "a.json", text);
    discover(&dir, &[])
}

fn err_of(text: &str) -> String {
    let err = load_one(text).unwrap_err();
    assert!(err.path.ends_with("a.json"), "path: {:?}", err.path);
    err.message
}

#[test]
fn key_for_handles_both_separators() {
    assert_eq!(
        key_for(Path::new("t"), Path::new("t\\billing\\invoice.json")),
        "billing/invoice"
    );
    assert_eq!(
        key_for(Path::new("t"), Path::new("t/billing/invoice.json")),
        "billing/invoice"
    );
}

#[test]
fn defaults_apply() {
    let files = load_one(
        &json!({"cases": [{"name": "c", "expect": {"data": 1},
            "http": [{"request": {"method": "GET", "url": "https://x/y"}, "response": {}}],
            "allowed_hosts": ["x"]}]})
        .to_string(),
    )
    .unwrap();
    let case = &files[0].cases[0];
    assert_eq!(case.profile, CaseProfile::Deterministic);
    assert_eq!(case.r#match, MatchMode::Equal);
    assert_eq!(case.http[0].response.status, 200);
    assert_eq!(case.http[0].times, 1);
    assert!(!case.live);
    assert_eq!(files[0].key, "a");
}

#[test]
fn schema_key_allowed() {
    let files =
        load_one(r#"{"$schema": "x.json", "cases": [{"name": "c", "expect": {"data": 1}}]}"#)
            .unwrap();
    assert_eq!(files[0].cases.len(), 1);
}

#[test]
fn invalid_json_errors() {
    assert!(!err_of("{nope").is_empty());
}

#[test]
fn sys_in_case_errors() {
    let msg = err_of(r#"{"cases": [{"name": "c", "sys": {}, "expect": {"data": 1}}]}"#);
    assert!(msg.contains("sys"), "{msg}");
}

#[test]
fn config_in_case_errors() {
    let msg = err_of(r#"{"cases": [{"name": "c", "config": {}, "expect": {"data": 1}}]}"#);
    assert!(msg.contains("config"), "{msg}");
}

#[test]
fn empty_name_errors() {
    let msg = err_of(r#"{"cases": [{"name": "", "expect": {"data": 1}}]}"#);
    assert!(msg.contains("name"), "{msg}");
}

#[test]
fn duplicate_name_errors() {
    let msg = err_of(
        r#"{"cases": [{"name": "d", "expect": {"data": 1}}, {"name": "d", "expect": {"data": 2}}]}"#,
    );
    assert!(msg.contains("duplicate") && msg.contains('d'), "{msg}");
}

#[test]
fn http_without_allowed_hosts_errors() {
    let msg = err_of(
        r#"{"cases": [{"name": "c", "expect": {"data": 1},
            "http": [{"request": {"method": "GET", "url": "https://x"}, "response": {}}]}]}"#,
    );
    assert!(
        msg.contains("fixtures need allowed_hosts to enable $std.http"),
        "{msg}"
    );
    assert!(msg.contains("\"c\"") || msg.contains("case c"), "{msg}");
}

#[test]
fn live_with_http_errors() {
    let msg = err_of(
        r#"{"cases": [{"name": "c", "live": true, "allowed_hosts": ["x"], "expect": {"data": 1},
            "http": [{"request": {"method": "GET", "url": "https://x"}, "response": {}}]}]}"#,
    );
    assert!(msg.contains("live"), "{msg}");
}

#[test]
fn live_overrides_profile_to_full() {
    let files = load_one(
        r#"{"cases": [{"name": "c", "live": true, "profile": "deterministic",
            "expect": {"data": 1}}]}"#,
    )
    .unwrap();
    assert_eq!(files[0].cases[0].profile, CaseProfile::Full);
}

#[test]
fn empty_expect_errors() {
    let msg = err_of(r#"{"cases": [{"name": "c", "expect": {}}]}"#);
    assert!(msg.contains("expect"), "{msg}");
}

#[test]
fn null_error_counts_as_absent() {
    let msg = err_of(r#"{"cases": [{"name": "c", "expect": {"error": null}}]}"#);
    assert!(msg.contains("expect"), "{msg}");
    let files =
        load_one(r#"{"cases": [{"name": "c", "expect": {"data": 1, "error": null}}]}"#).unwrap();
    assert!(files[0].cases[0].expect.error.is_none());
}

#[test]
fn zero_times_errors() {
    let msg = err_of(
        r#"{"cases": [{"name": "c", "allowed_hosts": ["x"], "expect": {"data": 1},
            "http": [{"request": {"method": "GET", "url": "https://x"}, "response": {}, "times": 0}]}]}"#,
    );
    assert!(msg.contains("times"), "{msg}");
}

#[test]
fn match_field_renamed() {
    let files = load_one(r#"{"cases": [{"name": "c", "match": "subset", "expect": {"data": 1}}]}"#)
        .unwrap();
    assert_eq!(files[0].cases[0].r#match, MatchMode::Subset);
}

#[test]
fn case_fields_listed() {
    assert_eq!(
        CASE_FIELDS,
        &[
            "name",
            "context",
            "profile",
            "allowed_hosts",
            "currency",
            "http",
            "live",
            "expect",
            "match"
        ]
    );
}

#[test]
fn discover_sorts_walks_and_filters() {
    let dir = temp_dir();
    let ok = r#"{"cases": [{"name": "c", "expect": {"data": 1}}]}"#;
    write(&dir, "billing/invoice.json", ok);
    write(&dir, "acme/x.json", ok);
    write(&dir, "acme/notes.txt", "ignored");
    let all = discover(&dir, &[]).unwrap();
    let keys: Vec<&str> = all.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["acme/x", "billing/invoice"]);

    let some = discover(&dir, &["billing".to_owned()]).unwrap();
    let keys: Vec<&str> = some.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(keys, ["billing/invoice"]);
}

#[test]
fn missing_dir_is_error() {
    let dir = temp_dir().join("nope");
    let err = discover(&dir, &[]).unwrap_err();
    assert_eq!(err.path, dir);
}

#[test]
fn null_data_is_expected_null() {
    let files = load_one(r#"{"cases": [{"name": "c", "expect": {"data": null}}]}"#).unwrap();
    assert_eq!(files[0].cases[0].expect.data, Some(serde_json::Value::Null));
}

#[test]
fn null_arrays_rejected() {
    for field in ["effects", "logs", "requests"] {
        let msg = err_of(&format!(
            r#"{{"cases": [{{"name": "c", "expect": {{"data": 1, "{field}": null}}}}]}}"#
        ));
        assert!(
            msg.contains(field) && msg.contains("must be an array") && msg.contains("\"c\""),
            "{msg}"
        );
    }
}

#[test]
fn live_with_expect_requests_errors() {
    let msg = err_of(r#"{"cases": [{"name": "c", "live": true, "expect": {"requests": []}}]}"#);
    assert!(
        msg.contains("expect.requests") && msg.contains("live"),
        "{msg}"
    );
}

#[test]
fn fixture_body_null_is_kept_as_explicit_null() {
    let files = load_one(
        r#"{"cases": [{"name": "c", "allowed_hosts": ["x"], "expect": {"data": 1},
            "http": [{"request": {"method": "POST", "url": "https://x", "body": null}, "response": {}},
                     {"request": {"method": "GET", "url": "https://x"}, "response": {}}]}]}"#,
    )
    .unwrap();
    let http = &files[0].cases[0].http;
    assert_eq!(http[0].request.body, Some(serde_json::Value::Null));
    assert_eq!(http[1].request.body, None);
}
