//! Per-request observability: tracing spans, the metrics endpoint, response assembly with the
//! diagnostic `logs` channel, and capability-latency recording.

use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response as AxumResponse};
use tokio::task;
use tracing::field::Empty;
use tracing_opentelemetry::OpenTelemetrySpanExt as _;
use uuid::Uuid;

use opentelemetry::global;
use opentelemetry::propagation::Extractor;
use opentelemetry::trace::{Status, TraceContextExt as _};

use runlet_core::engine::{EngineError, ExecOutcome};
use runlet_core::host::{ExecMetrics, Outcome};
use runlet_core::metrics::{Capability, Metrics};

use super::{AppState, Meta, RespCfg, engine_error_response, success_response};

/// Adapts an axum [`HeaderMap`] to the `OTel` [`Extractor`] interface so the W3C
/// `traceparent`/`tracestate` propagator can read the incoming trace context.
pub(crate) struct HeaderExtractor<'a>(&'a HeaderMap);

impl Extractor for HeaderExtractor<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|value| value.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(HeaderName::as_str).collect()
    }
}

/// Builds the `/execute` request span. Continues the edge trace when a valid W3C `traceparent`
/// is present (parent-based sampling honors its decision), else starts a fresh root. The `partition`
/// attribute and the terminal `outcome` are declared empty and filled later via `Span::current()`.
/// Caller identity (tenant/user/plan) is never recorded here: it belongs on the gateway's spans.
pub(crate) fn build_request_span(headers: &HeaderMap) -> tracing::Span {
    let span = tracing::info_span!(
        "execute",
        otel.kind = "server",
        partition = Empty,
        outcome = Empty,
    );
    let parent = global::get_text_map_propagator(|prop| prop.extract(&HeaderExtractor(headers)));
    span.set_parent(parent);
    span
}

/// The active `OTel` trace id as a string. Valid (propagated or box-rooted) when tracing is
/// enabled; a fresh UUID when it is disabled (no `OTel` layer ⇒ no valid span context).
pub(crate) fn current_trace_id() -> String {
    let context = tracing::Span::current().context();
    let span_context = context.span().span_context().clone();
    if span_context.is_valid() {
        span_context.trace_id().to_string()
    } else {
        Uuid::new_v4().to_string()
    }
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

/// Records the terminal `outcome` on the current request span, marking the span as errored for
/// any non-success outcome (so trace backends surface it).
pub(crate) fn record_span_outcome(outcome: &str) {
    let span = tracing::Span::current();
    let _ = span.record("outcome", outcome);
    if outcome != "success" {
        span.set_status(Status::error(outcome.to_owned()));
    }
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
    for metric in &exec.s3 {
        metrics.observe_op(Capability::S3, metric.duration_us());
    }
}
