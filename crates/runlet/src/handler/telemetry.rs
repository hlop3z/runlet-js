//! Per-request observability: correlation-only trace ids (W3C `traceparent`), tracing spans,
//! the metrics endpoint, response assembly with the diagnostic `logs` channel, and
//! capability-latency recording.

use std::sync::LazyLock;

use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response as AxumResponse};
use tokio::task;
use tracing::field::Empty;
use uuid::Uuid;

use opentelemetry::propagation::{Extractor, TextMapPropagator as _};
use opentelemetry::trace::TraceContextExt as _;
use opentelemetry_sdk::propagation::TraceContextPropagator;

use runlet_core::engine::{EngineError, ExecOutcome};
use runlet_core::host::{ExecMetrics, Outcome};
use runlet_core::metrics::{Capability, Metrics};

use super::{AppState, Meta, RespCfg, engine_error_response, success_response};

/// The W3C trace-context propagator — the adopted (not hand-rolled) `traceparent` parser.
/// No global propagator or tracer provider is installed: spans are never exported, so the
/// propagator is used directly, only to *read* the incoming trace context.
static PROPAGATOR: LazyLock<TraceContextPropagator> =
    LazyLock::new(TraceContextPropagator::default);

/// Adapts an axum [`HeaderMap`] to the `opentelemetry` crate's [`Extractor`] trait so the
/// W3C `traceparent`/`tracestate` propagator can read the incoming trace context.
pub(crate) struct HeaderExtractor<'a>(&'a HeaderMap);

impl Extractor for HeaderExtractor<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|value| value.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(HeaderName::as_str).collect()
    }
}

/// Resolves the request's correlation trace id: the propagated id when a valid W3C
/// `traceparent` is present, else a fresh UUID. A malformed or all-zero header degrades
/// to the fallback silently — correlation never fails a request.
pub(crate) fn resolve_trace_id(headers: &HeaderMap) -> String {
    let context = PROPAGATOR.extract(&HeaderExtractor(headers));
    let span = context.span();
    let span_context = span.span_context();
    if span_context.is_valid() {
        span_context.trace_id().to_string()
    } else {
        Uuid::new_v4().to_string()
    }
}

/// Builds the `/execute` request span and the resolved correlation trace id. The id is
/// recorded as a span field so every JSON log line inside the request carries the same
/// `trace_id` the response's `meta` will. The partition attribute and the terminal
/// `outcome` are declared empty and filled later via `Span::current()`. Caller identity
/// (tenant/user/plan) is never recorded here: it belongs on the gateway's spans.
pub(crate) fn build_request_span(headers: &HeaderMap) -> (tracing::Span, String) {
    let span = tracing::info_span!(
        "execute",
        trace_id = Empty,
        partition = Empty,
        outcome = Empty,
    );
    let trace_id = resolve_trace_id(headers);
    let _ = span.record("trace_id", trace_id.as_str());
    (span, trace_id)
}

/// Records the resolved partition key as an attribute on the current request span (a span
/// attribute only — never a metric label, to keep metric cardinality bounded). No-op for the shared
/// default partition.
pub(crate) fn record_partition_attr(partition: Option<&str>) {
    if let Some(key) = partition {
        // `record` returns `&Span` for chaining; discard it (a `Copy` reference, so `let _` not `drop`).
        let _ = tracing::Span::current().record("partition", key);
    }
}

/// The span `outcome` label for an engine error, mirroring the metric outcome buckets in
/// `Metrics::record_engine_error` so span and metric agree.
pub(crate) const fn engine_error_outcome(err: &EngineError) -> &'static str {
    match *err {
        EngineError::Syntax(_)
        | EngineError::ScriptNotFound(_)
        | EngineError::ModuleNotFound(_)
        | EngineError::HandlerNotDefined
        | EngineError::Script { .. } => "script_error",
        EngineError::Capability(_) => "capability_error",
        EngineError::Timeout { .. } => "timeout",
        EngineError::MemoryLimit => "memory_limit",
        EngineError::Malformed(_) | EngineError::OutputTooLarge { .. } => "malformed_response",
        EngineError::Internal(_) | EngineError::ShuttingDown => "internal_error",
    }
}

/// Records the terminal `outcome` on the current request span (it rides the JSON log lines;
/// spans are correlation-only, never exported).
pub(crate) fn record_span_outcome(outcome: &str) {
    let _ = tracing::Span::current().record("outcome", outcome);
}

/// `GET /metrics` — Prometheus text exposition of the process-wide counters and live
/// gauges (bulkhead permits read off the semaphore).
pub(crate) async fn metrics(State(state): State<AppState>) -> impl IntoResponse {
    let available = state.limiter.available_permits();
    let cache = state.host.bytecode_cache_stats();
    let body = state
        .metrics
        .render(available, state.bulkhead_capacity, cache);
    (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/plain; version=0.0.4")],
        body,
    )
}

/// Turns the `spawn_blocking` result into the final HTTP response, attaching metrics to
/// `meta` on success and classifying the error otherwise. The captured diagnostic `logs` are
/// surfaced on the response whenever any were recorded, on both the success and error paths
/// (capture-on-failure); routing them further is the gateway's decision.
pub(crate) fn build_response(
    result: Result<Result<Outcome, EngineError>, task::JoinError>,
    base_meta: Meta,
    cfg: RespCfg,
    state: &AppState,
) -> AxumResponse {
    let metrics: &Metrics = &state.metrics;
    // Record latency for every execution that ran (shed/rejected requests return earlier).
    metrics.observe_execution(base_meta.exec_time_us);
    match result {
        Ok(Ok(exec)) => {
            record_capability_latencies(metrics, &exec.metrics);
            let Outcome {
                result: exec_result,
                effects,
                logs,
                metrics: exec_metrics,
            } = exec;
            let meta = base_meta.with_metrics(exec_metrics);
            // Omitted when nothing was logged, keeping the response byte-compatible.
            let surfaced = (!logs.is_empty()).then_some(logs.as_slice());
            match exec_result {
                ExecOutcome::Success(js_json) => {
                    metrics.record_success();
                    record_span_outcome("success");
                    success_response(&js_json, meta, &effects, surfaced, cfg)
                }
                ExecOutcome::Error(engine_err) => {
                    let outcome = engine_error_outcome(&engine_err);
                    metrics.record_engine_error(&engine_err);
                    record_span_outcome(outcome);
                    engine_error_response(engine_err, meta, &effects, surfaced, cfg)
                }
            }
        }
        Ok(Err(engine_err)) => {
            metrics.record_engine_error(&engine_err);
            record_span_outcome(engine_error_outcome(&engine_err));
            // No Outcome ⇒ no captured effects or logs.
            engine_error_response(engine_err, base_meta, &[], None, cfg)
        }
        Err(join_err) => {
            let engine_err = EngineError::Internal(format!("task panicked: {join_err}"));
            metrics.record_engine_error(&engine_err);
            record_span_outcome(engine_error_outcome(&engine_err));
            engine_error_response(engine_err, base_meta, &[], None, cfg)
        }
    }
}

/// Feeds every per-op duration from a finished execution into its capability's latency
/// histogram, so `/metrics` can show which downstream is slow, not just total exec time.
pub(crate) fn record_capability_latencies(metrics: &Metrics, exec: &ExecMetrics) {
    for metric in &exec.http {
        metrics.observe_op(Capability::Http, metric.duration_us());
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_trace_id;
    use axum::http::{HeaderMap, HeaderValue};

    fn headers_with(traceparent: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        drop(headers.insert(
            "traceparent",
            HeaderValue::from_str(traceparent).expect("test header is valid"),
        ));
        headers
    }

    /// A valid W3C `traceparent` is adopted verbatim as the correlation id.
    #[test]
    fn valid_traceparent_adopted() {
        let trace_id = "4bf92f3577b34da6a3ce929d0e0e4729";
        let headers = headers_with(&format!("00-{trace_id}-00f067aa0ba902b7-01"));
        assert_eq!(resolve_trace_id(&headers), trace_id);
    }

    /// A malformed header degrades to a fresh UUID (correlation never fails a request).
    #[test]
    fn malformed_traceparent_falls_back() {
        let headers = headers_with("not-a-traceparent");
        let id = resolve_trace_id(&headers);
        assert_eq!(id.len(), 36, "UUID v4 string length, got {id}");
        assert!(id.contains('-'), "UUID shape, got {id}");
    }

    /// The all-zero (invalid) trace id from a header falls back to a fresh UUID.
    #[test]
    fn all_zero_traceparent_falls_back() {
        let headers = headers_with("00-00000000000000000000000000000000-00f067aa0ba902b7-01");
        let id = resolve_trace_id(&headers);
        assert!(
            !id.starts_with("0000"),
            "all-zero id must not survive, got {id}"
        );
    }

    /// No `traceparent` at all ⇒ fresh UUID.
    #[test]
    fn absent_traceparent_falls_back() {
        let headers = HeaderMap::new();
        let id = resolve_trace_id(&headers);
        assert_eq!(id.len(), 36, "UUID v4 string length, got {id}");
    }
}
