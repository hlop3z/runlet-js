//! `runlet run` end-to-end tests (in-process, against a temp dir).

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use runlet_core::Profile;
use serde_json::Value;

use super::run::run_command;
use crate::cli::RunArgs;

const DOUBLE: &str = "function handler(ctx) { return json({ n: ctx.n * 2 }, null); }";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("runlet-run-{name}-{}", std::process::id()));
    let _gone = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn args(dir: &std::path::Path, target: &str, context: Option<&str>) -> RunArgs {
    let scripts = dir.join("scripts");
    fs::create_dir_all(&scripts).unwrap();
    fs::write(scripts.join("double.js"), DOUBLE).unwrap();
    fs::write(
        scripts.join("fails.js"),
        r#"function handler() { return json(null, { code: "NOPE" }); }"#,
    )
    .unwrap();
    let config = dir.join("config.json");
    let scripts_json = scripts.to_string_lossy().replace('\\', "/");
    fs::write(&config, format!(r#"{{"scripts_dir":"{scripts_json}"}}"#)).unwrap();
    RunArgs {
        target: target.to_owned(),
        context: context.map(str::to_owned),
        profile: Profile::Full,
        allow_hosts: Vec::new(),
        sys: None,
        config,
    }
}

fn run(args: &RunArgs) -> (Option<ExitCode>, Value) {
    let mut out = Vec::new();
    let code = run_command(args, &mut out).ok();
    let json = serde_json::from_slice(&out).unwrap_or(Value::Null);
    (code, json)
}

fn ctx_file(dir: &std::path::Path, body: &str) -> String {
    let path = dir.join("ctx.json");
    fs::write(&path, body).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn inline_file_runs() {
    let dir = scratch("inline");
    let script = dir.join("s.js");
    fs::write(&script, DOUBLE).unwrap();
    let ctx = ctx_file(&dir, r#"{"n":2}"#);
    let a = args(&dir, &script.to_string_lossy(), Some(&ctx));
    let (code, json) = run(&a);
    assert_eq!(code, Some(ExitCode::SUCCESS), "exit 0");
    assert_eq!(json["data"], serde_json::json!({"n":4}), "doubled");
}

#[test]
fn key_mode_runs() {
    let dir = scratch("key");
    let ctx = ctx_file(&dir, r#"{"n":5}"#);
    let a = args(&dir, "double", Some(&ctx));
    let (code, json) = run(&a);
    assert_eq!(code, Some(ExitCode::SUCCESS), "exit 0");
    assert_eq!(json["data"]["n"], 10, "doubled");
}

#[test]
fn handler_error_exits_1() {
    let dir = scratch("herr");
    let a = args(&dir, "fails", None);
    let (code, json) = run(&a);
    assert_eq!(code, Some(ExitCode::from(1)), "exit 1");
    assert_eq!(json["error"]["code"], "NOPE", "handler error verbatim");
}

#[test]
fn unknown_key_exits_1() {
    let dir = scratch("nokey");
    let a = args(&dir, "missing", None);
    let (code, json) = run(&a);
    assert_eq!(code, Some(ExitCode::from(1)), "exit 1");
    assert_eq!(json["error"]["code"], "SCRIPT_NOT_FOUND", "not found code");
}

#[test]
fn non_object_context_is_a_usage_failure() {
    let dir = scratch("arr");
    let ctx = ctx_file(&dir, "[1]");
    let a = args(&dir, "double", Some(&ctx));
    let mut out = Vec::new();
    assert!(run_command(&a, &mut out).is_err(), "array context rejected");
}

#[test]
fn missing_context_file_is_a_usage_failure() {
    let dir = scratch("noctx");
    let a = args(&dir, "double", Some("/definitely/not/here.json"));
    let mut out = Vec::new();
    assert!(
        run_command(&a, &mut out).is_err(),
        "unreadable context rejected"
    );
}

#[test]
fn bad_config_is_a_usage_failure() {
    let dir = scratch("badcfg");
    let a = args(&dir, "double", None);
    fs::write(&a.config, "{ not json").unwrap();
    let mut out = Vec::new();
    assert!(run_command(&a, &mut out).is_err(), "bad config rejected");
}
