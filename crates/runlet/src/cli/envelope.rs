//! The CLI result envelope: `{data, error, effects, logs, meta}` as a [`serde_json::Value`].
//!
//! Mirrors the HTTP front's envelope (`handler/response.rs`) without the axum types. Unlike the
//! HTTP response, `effects` and `logs` are always present (empty arrays) so a consumer of the CLI
//! output never has to test for their absence.

use runlet_core::host::Outcome;
use runlet_core::{EngineError, ExecOutcome};
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// The handler's own `{data, error}` output; an absent key reads as `null`.
#[derive(Deserialize)]
struct HandlerEnvelope {
    /// The handler's `data`.
    #[serde(default)]
    data: Value,
    /// The handler's `error` (non-null ⇒ the script reported failure).
    #[serde(default)]
    error: Value,
}

/// Projects a classified engine error to `(data = null, error = envelope)`.
fn engine_error_parts(
    err: EngineError,
    error_debug: bool,
    timeout_retryable: bool,
) -> (Value, Value) {
    let envelope = err.into_envelope(error_debug, timeout_retryable);
    // Serializing a plain struct cannot realistically fail; keep the error non-null regardless.
    let error = serde_json::to_value(envelope).unwrap_or_else(|_| json!({ "code": "INTERNAL" }));
    (Value::Null, error)
}

/// Serializes `value`, falling back to an empty array (the shape of an empty list).
fn array_or_empty<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or_else(|_| Value::Array(Vec::new()))
}

/// Assembles the CLI envelope `{data, error, effects, logs, meta: {exec_time_us, io}}`.
///
/// A handler-returned `{data, error}` passes through verbatim; an engine error becomes
/// `err.into_envelope(error_debug, timeout_retryable)`; a handler response that is not a valid
/// envelope becomes [`EngineError::Malformed`], as on the HTTP path.
pub(crate) fn outcome_json(
    outcome: Outcome,
    exec_time_us: u128,
    error_debug: bool,
    timeout_retryable: bool,
) -> Value {
    let Outcome {
        result,
        effects,
        logs,
        metrics,
    } = outcome;
    let (data, error) = match result {
        ExecOutcome::Success(js_json) => match serde_json::from_str::<HandlerEnvelope>(&js_json) {
            Ok(handler) => (handler.data, handler.error),
            Err(parse_err) => engine_error_parts(
                EngineError::Malformed(format!("malformed handler response: {parse_err}")),
                error_debug,
                timeout_retryable,
            ),
        },
        ExecOutcome::Error(err) => engine_error_parts(err, error_debug, timeout_retryable),
    };

    let mut io = Map::new();
    if !metrics.http.is_empty() {
        let _prev = io.insert("http".to_owned(), array_or_empty(&metrics.http));
    }

    json!({
        "data": data,
        "error": error,
        "effects": array_or_empty(&effects),
        "logs": array_or_empty(&logs),
        "meta": { "exec_time_us": exec_time_us, "io": io },
    })
}

/// `true` when the envelope carries a non-null `error` (handler-returned or engine error).
pub(crate) fn outcome_failed(envelope: &Value) -> bool {
    !envelope.get("error").is_none_or(Value::is_null)
}
