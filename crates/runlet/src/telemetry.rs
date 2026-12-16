//! Observability init: structured JSON logs to stdout (always).
//!
//! Hybrid transport: metrics stay Prometheus PULL (`/metrics`, `runlet-core`); logs go to stdout
//! as JSON so a collector outage cannot lose them. Traces are **correlation-only** — there is no
//! span export: the box continues an incoming W3C `traceparent` when one is present and records
//! the resolved `trace_id` on the request's span (see `handler/telemetry.rs`), so every JSON log
//! line and the response's `meta.trace_id` carry the same id for gateway-side correlation.

use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, fmt};

/// Installs the global subscriber: an `env-filter` level gate and a JSON-to-stdout log layer.
/// Idempotent per process — call once at startup.
pub(crate) fn init() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_err| EnvFilter::new("info"));
    // Structured JSON logs to stdout; the request span's `trace_id` field rides each line (the
    // layer emits current-span fields), so logs correlate with `meta.trace_id`.
    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().json().with_current_span(true))
        .init();
}
