//! HTTP handler for the `/execute` endpoint: the single-execute path plus the shared
//! router state. The batch fan-out, response assembly, security gates, telemetry, and data
//! types live in submodules; this module owns `execute`/`run_execute`/`execute_blocking` and
//! re-exports the submodule surface used by the router (`main.rs`) and the tests.

use std::sync::Arc;
use std::time::Instant;

use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::HeaderMap;
use axum::response::Response as AxumResponse;
use tokio::task;
use tracing::Instrument as _;

use runlet_core::engine::{EngineError, LogLevel};
use runlet_core::host::{CapabilitySet, Invocation, LogicHost, Outcome};
use runlet_core::sandbox;

mod batch;
mod batch_items;
mod gates;
mod lifecycle;
mod response;
mod telemetry;
mod types;

// Submodule surface re-exported for the router (`main.rs`) and this module's single-execute path.
pub(crate) use batch::{
    BatchEnv, BatchItem, ItemErrorEnvelope, ItemSuccessEnvelope, RenderedItem, batch,
};
pub(crate) use batch_items::BatchItemCtx;
pub(crate) use batch_items::{
    build_shared_context, context_with_reserved, render_error_item, run_batch_item,
};
pub(crate) use gates::{
    admit, base_error_meta, enforce_auth, header_partition, malformed_request_response,
    request_error, resolve_partition, resolve_script,
};
pub(crate) use lifecycle::{render_slots, run_after_phase, run_before_phase};
pub(crate) use response::{
    Envelope, Meta, engine_error_response, projected_error_response, success_response,
    system_error_response,
};
pub(crate) use telemetry::{
    build_request_span, build_response, current_trace_id, metrics, record_capability_latencies,
    record_partition_attr,
};
pub(crate) use types::{
    AppState, ExecRequest, RAW_NULL, RequestConfig, RespCfg, ScriptSource, default_context,
};

// Names referenced only from this module's #[cfg(test)] submodules (via `super::`). Gated so the
// non-test bin build doesn't flag them as unused re-exports.
#[cfg(test)]
pub(crate) use batch::BatchRequest;
#[cfg(test)]
pub(crate) use gates::request_authorized;
#[cfg(test)]
pub(crate) use response::{Response, SystemErrorResponse};
#[cfg(test)]
pub(crate) use runlet_core::engine::{Effect, LogEntry};
#[cfg(test)]
pub(crate) use runlet_core::errors::ErrorEnvelope;
#[cfg(test)]
pub(crate) use serde_json::value::RawValue;

/// Executes a JS `handler(context)` and returns `{data, error, meta}` JSON.
///
/// Takes `Result<Json<…>, JsonRejection>` rather than `Json<…>` so a malformed or
/// type-confused body is handled here as a structured `{data, error, meta}` envelope,
/// instead of axum short-circuiting with its default plain-text rejection.
pub(crate) async fn execute(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<ExecRequest>, JsonRejection>,
) -> AxumResponse {
    // Wrap the whole request in a span that continues the edge trace (or starts a fresh root);
    // the partition attribute and the terminal outcome are recorded on it from within via
    // `Span::current()`, so no threading is needed through the pipeline.
    let span = build_request_span(&headers);
    run_execute(state, headers, payload).instrument(span).await
}

/// The `/execute` request pipeline. Runs inside the request span built by [`execute`], so
/// `tracing::Span::current()` here (and in [`build_response`]) is that span.
pub(crate) async fn run_execute(
    state: AppState,
    headers: HeaderMap,
    payload: Result<Json<ExecRequest>, JsonRejection>,
) -> AxumResponse {
    // Edge service credential (defense in depth) — reject before any body work.
    if let Some(rejected) = enforce_auth(&state, &headers) {
        return rejected;
    }

    // The active OTel trace id: propagated from the edge when a `traceparent` was present, the
    // box-started root id when tracing is enabled, or a fresh UUID when tracing is off.
    let trace_id = current_trace_id();

    let req = match payload {
        Ok(Json(req)) => req,
        Err(rejection) => {
            state.metrics.record_rejection();
            return malformed_request_response(&state, &rejection);
        }
    };
    let ExecRequest {
        script,
        key,
        partition: body_partition,
        log_level,
        context,
        config,
    } = req;
    // Fairness + cache key (Tier 5): the `X-Partition-Key` header, else the `partition` body field,
    // else the shared default (`None`). The box derives no identity; the gateway sets the key.
    let partition = resolve_partition(header_partition(&headers), body_partition);
    record_partition_attr(partition.as_deref());
    let context_bytes = context.get().len();

    let engine_cfg = state.engine_cfg;
    let cfg = state.resp_cfg();

    // Resolve exactly one of `script` / `key` into the source to execute.
    let source = match resolve_script(script, key.as_deref(), &state.registry) {
        Ok(source) => source,
        Err(rejection) => {
            state.metrics.record_rejection();
            let (_status, envelope) = *rejection;
            let meta = Meta::new(trace_id, 0, context_bytes, 0)
                .with_key(key)
                .with_partition(partition);
            // The status is a projection of the envelope (`SCRIPT_NOT_FOUND ⇒ 404`,
            // `SCRIPT_XOR_KEY ⇒ 400`); the tuple's status literal is superseded (D6).
            return projected_error_response(envelope, meta, cfg);
        }
    };
    let script_bytes = source.as_str().len();

    // Early validation — reject oversized inputs before spawning a task.
    if let Err((code, message)) = sandbox::validate_input_sizes(
        script_bytes,
        context_bytes,
        engine_cfg.max_script_size,
        engine_cfg.max_context_size,
    ) {
        state.metrics.record_rejection();
        let meta = Meta::new(trace_id, script_bytes, context_bytes, 0)
            .with_key(key)
            .with_partition(partition);
        // Oversize input is a caller fault that parks at `413` (projected from the
        // `SCRIPT_TOO_LARGE`/`CONTEXT_TOO_LARGE` code), not a generic `400`.
        return projected_error_response(request_error(code, message), meta, cfg);
    }

    let context_json: String = context.get().into();
    let start = Instant::now();

    // Acquire the per-partition (Tier 5) then global bulkhead (Tier 1) permits.
    let busy_meta = base_error_meta(
        &trace_id,
        script_bytes,
        context_bytes,
        key.as_deref(),
        partition.as_deref(),
    );
    let (partition_permit, permit) = match admit(&state, partition.as_deref(), busy_meta) {
        Ok(permits) => permits,
        Err(shed) => return *shed,
    };

    // Namespace the handler bytecode cache by the partition key so byte-identical source under
    // different partitions never shares an entry (no cross-partition dedup / compile-timing leak).
    // Cloned because the shared core takes it by value and `partition` is still needed for `meta`.
    let cache_ns = partition.clone();
    let result = execute_blocking(ExecuteBlocking {
        host: state.host.clone(),
        source,
        context_json,
        config,
        cache_ns,
        log_floor: log_level,
        default_currency: state.default_currency.clone(),
    })
    .await;

    // Execution finished — free the bulkhead + per-partition permits for the next request.
    drop(permit);
    drop(partition_permit);

    let exec_time_us = start.elapsed().as_micros();
    let base_meta = Meta::new(trace_id, script_bytes, context_bytes, exec_time_us)
        .with_key(key)
        .with_partition(partition);
    build_response(result, base_meta, cfg, &state)
}

/// Inputs for the shared blocking-execution core (grouped so the call sites and the
/// `spawn_blocking` closure stay within the argument-count lint).
pub(crate) struct ExecuteBlocking {
    /// The callable logic host (cloned per invocation; `Arc`-backed).
    host: LogicHost,
    /// The resolved script source (inline or registered).
    source: ScriptSource,
    /// Raw context JSON handed straight to `QuickJS`.
    context_json: String,
    /// Per-request capability configuration.
    config: RequestConfig,
    /// Bytecode-cache namespace (the partition key) — keeps byte-identical source under different
    /// partitions from sharing a cache entry.
    cache_ns: Option<String>,
    /// Per-request diagnostic-log floor override (the request's `log_level`). `None` uses the host's
    /// configured floor.
    log_floor: Option<LogLevel>,
    /// Operator-global default currency (the last cascade level). The per-request `config.currency`
    /// takes precedence; this is the fallback resolved inside the blocking closure.
    default_currency: Option<Arc<str>>,
}

/// Runs one invocation to completion on a blocking thread — the shared execute core for `/execute`
/// and each `/batch` item. Runs the invocation under the full-capability profile on the
/// `spawn_blocking` pool (`QuickJS` is synchronous and must never block a runtime worker).
pub(crate) async fn execute_blocking(
    params: ExecuteBlocking,
) -> Result<Result<Outcome, EngineError>, task::JoinError> {
    let ExecuteBlocking {
        host,
        source,
        context_json,
        config,
        cache_ns,
        log_floor,
        default_currency,
    } = params;
    task::spawn_blocking(move || -> Result<Outcome, EngineError> {
        // The HTTP front always runs the full-capability profile (the default) with no read-hook and
        // enables no composed capability, so only `caps` and the cache namespace differ from the
        // defaults.
        let caps = CapabilitySet {
            allowed_hosts: &config.allowed_hosts,
            s3: config.s3.as_ref(),
            sys: config.sys.as_ref(),
            io: &[],
        };
        let mut invocation = Invocation::inline(source.as_str(), &context_json).caps(caps);
        // Currency cascade (last two levels): per-request `config.currency` wins over the operator
        // default. The explicit `$(amount, currency)` arg (level 1) resolves script-side.
        if let Some(currency) = config.currency.as_deref().or(default_currency.as_deref()) {
            invocation = invocation.default_currency(currency);
        }
        if let Some(namespace) = cache_ns.as_deref() {
            invocation = invocation.cache_namespace(namespace);
        }
        if let Some(floor) = log_floor {
            invocation = invocation.log_level(floor);
        }
        host.run(invocation)
    })
    .await
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod log_mirror_tests;

#[cfg(test)]
mod partition_tests;

#[cfg(test)]
mod batch_tests;

#[cfg(test)]
mod execute_status_tests;
