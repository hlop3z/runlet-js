//! Batch per-item support: the per-item pipeline, item rendering, and the optional `before`/`after` lifecycle phases.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use serde_json::value::RawValue;
use tokio::sync::Semaphore;
use tokio::task;
use tracing::warn;

use runlet_core::engine::{EngineError, ExecOutcome};
use runlet_core::errors::ErrorEnvelope;
use runlet_core::host::Outcome;
use runlet_core::metrics::Metrics;
use runlet_core::sandbox;

use super::{
    AppState, BatchItem, Envelope, ExecuteBlocking, ItemErrorEnvelope, ItemSuccessEnvelope, Meta,
    RenderedItem, RespCfg, base_error_meta, execute_blocking, record_capability_latencies,
    request_error, resolve_script,
};

/// Renders one item's execution outcome (mirrors [`build_response`]): records per-item metrics,
/// then serializes the `{data, error, meta, id?}` envelope.
pub(crate) fn render_executed_item(
    state: &AppState,
    result: Result<Result<Outcome, EngineError>, task::JoinError>,
    base_meta: Meta,
    id: Option<&str>,
) -> RenderedItem {
    let metrics: &Metrics = &state.metrics;
    metrics.observe_execution(base_meta.exec_time_us);
    match result {
        Ok(Ok(exec)) => {
            record_capability_latencies(metrics, &exec.metrics);
            let meta = base_meta.with_metrics(exec.metrics);
            match exec.result {
                ExecOutcome::Success(js_json) => {
                    metrics.record_success();
                    render_success_item(&js_json, &meta, id, state.resp_cfg())
                }
                ExecOutcome::Error(engine_err) => {
                    metrics.record_engine_error(&engine_err);
                    render_engine_error_item(engine_err, &meta, id, state.resp_cfg())
                }
            }
        }
        Ok(Err(engine_err)) => {
            metrics.record_engine_error(&engine_err);
            render_engine_error_item(engine_err, &base_meta, id, state.resp_cfg())
        }
        Err(join_err) => {
            let engine_err = EngineError::Internal(format!("task panicked: {join_err}"));
            metrics.record_engine_error(&engine_err);
            render_engine_error_item(engine_err, &base_meta, id, state.resp_cfg())
        }
    }
}

/// Serializes a success item from the JS `{data, error}` output + meta + id. A JS output that does
/// not parse is rendered as a `MALFORMED_RESPONSE` error item instead (mirrors [`success_response`]).
pub(crate) fn render_success_item(
    js_json: &str,
    meta: &Meta,
    id: Option<&str>,
    cfg: RespCfg,
) -> RenderedItem {
    match serde_json::from_str::<Envelope<'_>>(js_json) {
        Ok(env) => {
            let envelope = ItemSuccessEnvelope {
                data: env.data,
                error: env.error,
                meta,
                id,
            };
            let body = serde_json::to_string(&envelope)
                .unwrap_or_else(|_err| fallback_item_body(&meta.trace_id));
            RenderedItem { body, ok: true }
        }
        Err(parse_err) => {
            let envelope =
                EngineError::Malformed(format!("malformed handler response: {parse_err}"))
                    .into_envelope(cfg.error_debug, cfg.timeout_retryable);
            render_error_item(&envelope, meta, id)
        }
    }
}

/// Serializes an engine-error item, logging the raw cause server-side keyed by `trace_id` (mirrors
/// [`engine_error_response`]). A `/batch` item's classification rides its rendered envelope inside
/// the `200` batch (design D4) — the projected HTTP status applies to single `/execute` only.
pub(crate) fn render_engine_error_item(
    err: EngineError,
    meta: &Meta,
    id: Option<&str>,
    cfg: RespCfg,
) -> RenderedItem {
    warn!(trace_id = %meta.trace_id, error = ?err, "batch item system error");
    let envelope = err.into_envelope(cfg.error_debug, cfg.timeout_retryable);
    render_error_item(&envelope, meta, id)
}

/// Serializes a system-error item: `{ data: null, error, meta, id? }`.
pub(crate) fn render_error_item(
    error: &ErrorEnvelope,
    meta: &Meta,
    id: Option<&str>,
) -> RenderedItem {
    let envelope = ItemErrorEnvelope {
        data: None,
        error,
        meta,
        id,
    };
    let body =
        serde_json::to_string(&envelope).unwrap_or_else(|_err| fallback_item_body(&meta.trace_id));
    RenderedItem { body, ok: false }
}

/// A minimal valid item body used only if serializing an item envelope somehow fails (unreachable in
/// practice — the fields are plain JSON).
pub(crate) fn fallback_item_body(trace_id: &str) -> String {
    format!(
        "{{\"data\":null,\"error\":{{\"code\":\"INTERNAL_ERROR\"}},\"meta\":{{\"trace_id\":{trace_id:?}}}}}"
    )
}

// ===== Batch lifecycle: before → items → after (design D1/D2, RQ1–RQ3) =====

/// Merges framework-supplied read-only `reserved` keys into a JSON **object** `context`, returning the
/// serialized result. Values are kept as `RawValue` so number fidelity survives the round-trip; a
/// reserved key overwrites a same-named field the caller declared (the framework value wins). Returns
/// `None` when `context` is not a JSON object (the caller decides how to surface that).
pub(crate) fn context_with_reserved(
    context: &RawValue,
    reserved: &[(&str, &str)],
) -> Option<String> {
    let mut map: BTreeMap<String, Box<RawValue>> = serde_json::from_str(context.get()).ok()?;
    for &(key, value) in reserved {
        let _prev = map.insert(
            key.to_owned(),
            RawValue::from_string(value.to_owned()).ok()?,
        );
    }
    serde_json::to_string(&map).ok()
}

/// Builds the immutable shared context from the `shared` seed and `before`'s returned `data` (design
/// D4/RQ3). `None` ⇒ neither was supplied (no injection, byte-identical to the pre-lifecycle path).
/// When both are JSON objects they shallow-merge with `before`'s data winning; otherwise `before`'s
/// data (when present) is the shared context verbatim and the seed is ignored.
pub(crate) fn build_shared_context(
    seed: Option<&RawValue>,
    before_data: Option<&RawValue>,
) -> Option<String> {
    match (seed, before_data) {
        (None, None) => None,
        (Some(seed_only), None) => Some(seed_only.get().to_owned()),
        (None, Some(data)) => Some(data.get().to_owned()),
        (Some(seed_obj), Some(data)) => Some(
            match (
                serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(seed_obj.get()),
                serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(data.get()),
            ) {
                (Ok(mut merged), Ok(over)) => {
                    merged.extend(over);
                    serde_json::to_string(&merged).unwrap_or_else(|_err| data.get().to_owned())
                }
                _ => data.get().to_owned(),
            },
        ),
    }
}

/// Inputs for running one batch item (grouped to stay within the argument-count lint).
pub(crate) struct BatchItemCtx<'a> {
    /// Shared application state.
    pub(crate) state: &'a AppState,
    /// This batch's fair-share concurrency gate.
    pub(crate) gate: Arc<Semaphore>,
    /// The request's fairness/cache key (shared across items).
    pub(crate) partition: Option<&'a str>,
    /// The batch correlation id (every item's `meta.trace_id`).
    pub(crate) trace_id: &'a str,
    /// The item to run.
    pub(crate) item: BatchItem,
    /// The immutable shared context built by the `before` phase (serialized JSON), or `None` when the
    /// batch has no lifecycle. When present it is injected read-only into the item's context object
    /// under the reserved `shared` key (design D4/RQ3); the `Arc` is shared, never cloned per item.
    pub(crate) shared: Option<Arc<str>>,
}

/// Runs one batch item through the same per-request machinery as `/execute`, rendering a per-item
/// envelope instead of an HTTP status: resolve script → validate size → admit (queue) → execute →
/// render. Every gate is the exact function `/execute` uses, evaluated per item.
pub(crate) async fn run_batch_item(ctx: BatchItemCtx<'_>) -> RenderedItem {
    let BatchItemCtx {
        state,
        gate,
        partition,
        trace_id,
        item,
        shared,
    } = ctx;
    let BatchItem {
        script,
        key,
        context,
        config,
        id,
    } = item;
    let id_ref = id.as_deref();
    let context_bytes = context.get().len();

    // Resolve exactly one of script/key.
    let source = match resolve_script(script, key.as_deref(), &state.registry) {
        Ok(source) => source,
        Err(boxed) => {
            let (_status, envelope) = *boxed;
            let meta = base_error_meta(trace_id, 0, context_bytes, key.as_deref(), partition);
            return render_error_item(&envelope, &meta, id_ref);
        }
    };
    let script_bytes = source.as_str().len();

    // Per-item input-size validation.
    if let Err((code, message)) = sandbox::validate_input_sizes(
        script_bytes,
        context_bytes,
        state.engine_cfg.max_script_size,
        state.engine_cfg.max_context_size,
    ) {
        let meta = base_error_meta(
            trace_id,
            script_bytes,
            context_bytes,
            key.as_deref(),
            partition,
        );
        return render_error_item(&request_error(code, message), &meta, id_ref);
    }

    // Inject the immutable shared context (when the batch has a `before`/`shared` lifecycle) into the
    // item's context object under the reserved `shared` key (design D4/RQ3). Requires an object
    // context (the default and near-universal shape); a non-object context alongside a shared context
    // is a per-item caller error. No shared context ⇒ the item's context passes through verbatim.
    let context_json = if let Some(shared_json) = shared.as_deref() {
        let Some(merged) = context_with_reserved(&context, &[("shared", shared_json)]) else {
            let meta = base_error_meta(
                trace_id,
                script_bytes,
                context_bytes,
                key.as_deref(),
                partition,
            );
            let envelope = request_error(
                "INVALID_CONTEXT",
                "item context must be a JSON object when the batch supplies a shared context"
                    .to_owned(),
            );
            return render_error_item(&envelope, &meta, id_ref);
        };
        merged
    } else {
        context.get().to_owned()
    };

    // Admit: acquire this batch's fair-share slot (queues past the ceiling) then a global bulkhead
    // permit (queues; protects blocking threads). Both held across execution.
    let _slot = gate.acquire_owned().await.ok();
    let _global = Arc::clone(&state.limiter).acquire_owned().await.ok();

    let start = Instant::now();
    let result = execute_blocking(ExecuteBlocking {
        host: state.host.clone(),
        source,
        context_json,
        config,
        cache_ns: partition.map(str::to_owned),
        // Batch items do not surface logs; use the host's configured floor.
        log_floor: None,
        default_currency: state.default_currency.clone(),
    })
    .await;

    let exec_time_us = start.elapsed().as_micros();
    let base_meta = Meta::new(
        trace_id.to_owned(),
        script_bytes,
        context_bytes,
        exec_time_us,
    )
    .with_key(key)
    .with_partition(partition.map(str::to_owned));
    render_executed_item(state, result, base_meta, id_ref)
}
