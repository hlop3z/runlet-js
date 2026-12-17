//! `runlet test` runner end-to-end tests (in-process, against a temp project).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use super::file::{LoadedFile, discover};
use super::runner::{CaseResult, CaseStatus, run_case, test_command};
use crate::boot::{Booted, boot};
use crate::cli::TestArgs;

/// Calls the rates API through the real `$std.http.get(url, params)` wrapper (query string built
/// by the wrapper, not by the test).
const PRICING: &str = r#"function handler(ctx) {
  var res = $std.http.get("https://rates.example.com/v1/" + ctx.sku, {cur: "USD", n: 2});
  return json({ status: res.status, rate: res.data && res.data.rate, error: res.error || null });
}"#;

const SPIN: &str = "function handler() { while (true) {} }";

const CLOCK: &str = "function handler() { return json(typeof $std.datetime.now); }";

const FIXTURE_OK: &str = r#"{
  "request": {"method": "GET", "url": "https://rates.example.com/v1/A1?cur=USD&n=2"},
  "response": {"body": {"rate": 1.25}}
}"#;

/// A fresh scratch project: `scripts/` + `tests/` + `config.json` (engine timeout 200 ms).
fn project(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("runlet-test-{name}-{}", std::process::id()));
    let _gone = fs::remove_dir_all(&dir);
    let scripts = dir.join("scripts");
    let tests = dir.join("tests");
    fs::create_dir_all(&scripts).unwrap();
    fs::create_dir_all(&tests).unwrap();
    fs::write(scripts.join("pricing.js"), PRICING).unwrap();
    fs::write(scripts.join("spin.js"), SPIN).unwrap();
    fs::write(scripts.join("clock.js"), CLOCK).unwrap();
    let slash = |path: &Path| path.to_string_lossy().replace('\\', "/");
    fs::write(
        dir.join("config.json"),
        format!(
            r#"{{"scripts_dir":"{}","tests_dir":"{}","engine":{{"timeout_ms":200}}}}"#,
            slash(&scripts),
            slash(&tests)
        ),
    )
    .unwrap();
    dir
}

fn write_test(dir: &Path, key: &str, body: &str) {
    fs::write(dir.join("tests").join(format!("{key}.json")), body).unwrap();
}

fn args(dir: &Path) -> TestArgs {
    TestArgs {
        prefixes: Vec::new(),
        live: false,
        sys: None,
        config: dir.join("config.json"),
        verbose: false,
    }
}

fn load(dir: &Path) -> (Booted, Vec<LoadedFile>) {
    let booted = boot(&dir.join("config.json")).unwrap();
    let files = discover(&booted.config.tests_dir, &[]).unwrap();
    (booted, files)
}

/// Runs every case of every file (non-live mode).
fn run_all(dir: &Path) -> Vec<CaseResult> {
    let (booted, files) = load(dir);
    files
        .iter()
        .flat_map(|file| {
            file.cases
                .iter()
                .map(|case| run_case(&booted, &file.key, case, None, false))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn command(dir: &Path) -> (Result<ExitCode, String>, String) {
    let mut out = Vec::new();
    let code = test_command(&args(dir), &mut out).map_err(|err| err.to_string());
    (code, String::from_utf8(out).unwrap())
}

#[test]
fn query_string_built_by_wrapper_matches_fixture() {
    let dir = project("query");
    write_test(
        &dir,
        "pricing",
        &format!(
            r#"{{"cases":[{{"name":"rate","context":{{"sku":"A1"}},
              "allowed_hosts":["rates.example.com"],"http":[{FIXTURE_OK}],
              "expect":{{"data":{{"status":200,"rate":1.25,"error":null}}}}}}]}}"#
        ),
    );
    let results = run_all(&dir);
    assert_eq!(results.len(), 1);
    let result = &results[0];
    assert!(
        matches!(result.status, CaseStatus::Pass),
        "expected pass: {:?} {}",
        result.status,
        result.envelope
    );
    assert_eq!(result.key, "pricing");
    assert_eq!(result.name, "rate");
}

#[test]
fn missing_fixture_fails_without_network() {
    let dir = project("nofix");
    write_test(
        &dir,
        "pricing",
        r#"{"cases":[{"name":"rate","context":{"sku":"A1"},
          "allowed_hosts":["rates.example.com"],
          "expect":{"data":{"status":200,"rate":1.25,"error":null}}}]}"#,
    );
    let results = run_all(&dir);
    let result = &results[0];
    let CaseStatus::Fail(mismatches) = &result.status else {
        panic!("expected fail: {:?}", result.status);
    };
    assert!(
        mismatches.iter().any(|mismatch| mismatch.field == "http"),
        "http mismatch: {mismatches:?}"
    );
    // The fixture transport answered in-band: the request never reached the network.
    assert_eq!(result.envelope["data"]["status"], 0);
    assert_eq!(result.envelope["data"]["error"]["code"], "HTTP_NO_FIXTURE");
}

#[test]
fn timeout_is_asserted_as_error_code() {
    let dir = project("timeout");
    write_test(
        &dir,
        "spin",
        r#"{"cases":[{"name":"spins","expect":{"error":{"code":"TIMEOUT"}}}]}"#,
    );
    let results = run_all(&dir);
    assert!(
        matches!(results[0].status, CaseStatus::Pass),
        "expected pass: {:?} {}",
        results[0].status,
        results[0].envelope
    );
}

#[test]
fn live_case_skipped_without_live_flag() {
    let dir = project("live");
    write_test(
        &dir,
        "pricing",
        r#"{"cases":[{"name":"real","live":true,"context":{"sku":"A1"},
          "allowed_hosts":["rates.example.com"],"expect":{"data":{"status":200}}}]}"#,
    );
    let results = run_all(&dir);
    assert!(matches!(results[0].status, CaseStatus::Skipped));

    let (code, out) = command(&dir);
    assert_eq!(code, Ok(ExitCode::SUCCESS));
    assert!(out.contains("SKIP pricing › real (live)"), "{out}");
    assert!(out.contains("0 passed, 0 failed, 1 skipped"), "{out}");
}

#[test]
fn test_file_without_script_is_usage_error() {
    let dir = project("orphan");
    write_test(
        &dir,
        "clock",
        r#"{"cases":[{"name":"ok","expect":{"data":"undefined"}}]}"#,
    );
    write_test(
        &dir,
        "ghost",
        r#"{"cases":[{"name":"x","expect":{"data":1}}]}"#,
    );
    let (code, out) = command(&dir);
    let err = code.expect_err("missing script is an error (exit 2)");
    assert!(err.contains("ghost"), "{err}");
    assert!(out.is_empty(), "nothing ran: {out}");
}

#[test]
fn mixed_results_exit_1_with_summary() {
    let dir = project("mixed");
    write_test(
        &dir,
        "clock",
        r#"{"cases":[
          {"name":"good","expect":{"data":"undefined"}},
          {"name":"bad","expect":{"data":"nope"}}]}"#,
    );
    let (code, out) = command(&dir);
    assert_eq!(code, Ok(ExitCode::from(1)));
    assert!(out.contains("PASS clock › good"), "{out}");
    assert!(out.contains("FAIL clock › bad"), "{out}");
    assert!(
        out.contains(r#"  data: expected "nope" got "undefined""#),
        "{out}"
    );
    assert!(out.contains("1 passed, 1 failed, 0 skipped"), "{out}");
}

#[test]
fn deterministic_default_prunes_clock_full_keeps_it() {
    let dir = project("clock");
    write_test(
        &dir,
        "clock",
        r#"{"cases":[
          {"name":"default","expect":{"data":"undefined"}},
          {"name":"full","profile":"full","expect":{"data":"function"}}]}"#,
    );
    let results = run_all(&dir);
    for result in &results {
        assert!(
            matches!(result.status, CaseStatus::Pass),
            "{}: {:?} {}",
            result.name,
            result.status,
            result.envelope
        );
    }
}
