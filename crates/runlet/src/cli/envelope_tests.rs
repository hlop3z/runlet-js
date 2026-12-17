//! Envelope assembly tests.

use runlet_core::engine::{ExecOutcome, LogEntry, LogLevel};
use runlet_core::host::{ExecMetrics, Outcome};
use runlet_core::{Effect, EngineError};
use serde_json::value::RawValue;

use super::envelope::{outcome_failed, outcome_json};

fn outcome(result: ExecOutcome) -> Outcome {
    Outcome {
        result,
        effects: Vec::new(),
        logs: Vec::new(),
        metrics: ExecMetrics::default(),
    }
}

#[test]
fn success_envelope_has_data_and_empty_arrays() {
    let json = outcome_json(
        outcome(ExecOutcome::Success(
            r#"{"data":1,"error":null}"#.to_owned(),
        )),
        7,
        false,
        true,
    );
    assert_eq!(json["data"], 1, "data passes through");
    assert!(json["error"].is_null(), "error stays null");
    assert_eq!(
        json["effects"],
        serde_json::json!([]),
        "effects always present"
    );
    assert_eq!(json["logs"], serde_json::json!([]), "logs always present");
    assert_eq!(json["meta"]["exec_time_us"], 7, "exec time recorded");
    assert!(!outcome_failed(&json), "null error is not a failure");
}

#[test]
fn handler_error_is_a_failure() {
    let json = outcome_json(
        outcome(ExecOutcome::Success(
            r#"{"data":null,"error":{"code":"X"}}"#.to_owned(),
        )),
        0,
        false,
        true,
    );
    assert!(outcome_failed(&json), "non-null error fails");
    assert_eq!(json["error"]["code"], "X", "handler error verbatim");
}

#[test]
fn engine_error_becomes_envelope() {
    let json = outcome_json(
        outcome(ExecOutcome::Error(EngineError::Syntax("boom".to_owned()))),
        0,
        false,
        true,
    );
    assert!(json["data"].is_null(), "data is null on engine error");
    assert_eq!(json["error"]["code"], "SYNTAX_ERROR", "classifier code");
    assert!(outcome_failed(&json), "engine error fails");
}

#[test]
fn malformed_handler_response_is_an_error() {
    let json = outcome_json(
        outcome(ExecOutcome::Success("not json".to_owned())),
        0,
        false,
        true,
    );
    assert!(outcome_failed(&json), "malformed envelope fails");
    assert!(json["error"]["code"].is_string(), "carries a code");
}

#[test]
fn logs_and_effects_are_carried() {
    let mut out = outcome(ExecOutcome::Success(
        r#"{"data":null,"error":null}"#.to_owned(),
    ));
    out.logs.push(LogEntry {
        level: LogLevel::Info,
        template: "hi {x}".to_owned(),
        properties: RawValue::from_string(r#"{"x":1}"#.to_owned()).unwrap(),
        message: "hi 1".to_owned(),
        seq: 0,
        offset_us: None,
    });
    out.effects.push(Effect {
        kind: "k".to_owned(),
        value: RawValue::from_string("2".to_owned()).unwrap(),
    });
    let json = outcome_json(out, 0, false, true);
    assert_eq!(json["logs"][0]["level"], "info", "level kept");
    assert_eq!(json["logs"][0]["message"], "hi 1", "message kept");
    assert_eq!(json["effects"][0]["kind"], "k", "effect kind kept");
}
