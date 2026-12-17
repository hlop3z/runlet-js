//! The HTTP server: today's `/execute` front over a booted [`LogicHost`].

use std::error::Error;
use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use axum::serve::ListenerExt as _;
use tokio::net::TcpListener;
use tokio::signal;
use tokio::sync::Semaphore;
use tracing::info;

use runlet_core::metrics::Metrics;
use runlet_core::partition::PartitionLimiter;

use crate::boot::Booted;
use crate::handler::{self, AppState};

/// Runs the server until a shutdown signal, then drains and disposes the host.
///
/// # Errors
///
/// Returns an error if the exposure check fails or the listener cannot bind or serve.
pub(crate) async fn run(booted: Booted) -> Result<(), Box<dyn Error + Send + Sync>> {
    let Booted {
        host,
        registry,
        engine_cfg,
        config,
        module_count,
    } = booted;

    // Fail closed: refuse an exposed bind with no `/execute` auth gate (see config.rs).
    config.check_exposure()?;

    info!(
        memory_limit = config.engine.memory_limit,
        max_stack_size = config.engine.max_stack_size,
        timeout_ms = config.engine.timeout_ms,
        "engine config"
    );

    if config.debug {
        info!(
            "DEBUG MODE: SSRF private-IP block relaxed (local testing only — do not use in production)"
        );
    }
    if registry.count() > 0 {
        info!("script registry: {} scripts loaded", registry.count());
    }
    if module_count > 0 {
        info!("module registry: {module_count} modules loaded");
    }

    let access_token: Option<Arc<str>> = config.access_token.clone().map(Arc::from);
    info!(
        execute_auth = access_token.is_some(),
        "/execute bearer auth"
    );

    let pool_size = host.pool_stats().size;
    info!("JS runtime pool: {pool_size} slots");

    let body_limit = engine_cfg.max_body_size();
    let max_concurrent = engine_cfg.resolved_max_concurrent(pool_size);
    let per_partition = engine_cfg.max_concurrent_per_partition;
    let partition_buckets = engine_cfg.resolved_partition_buckets();
    info!("execution bulkhead: {max_concurrent} concurrent");
    let partition_limiter = PartitionLimiter::new(partition_buckets, per_partition);
    if partition_limiter.is_some() {
        info!(
            "per-partition fairness: {per_partition} concurrent/partition across {partition_buckets} buckets"
        );
    }

    // A cheap clone (all `Arc`-backed) kept out of `AppState` so the warm runtime pool can be
    // disposed after axum has drained in-flight requests.
    let host_lifecycle = host.clone();

    let state = AppState {
        host,
        registry,
        engine_cfg,
        error_debug: config.error_debug,
        limiter: Arc::new(Semaphore::new(max_concurrent)),
        partition_limiter,
        metrics: Arc::new(Metrics::default()),
        bulkhead_capacity: max_concurrent,
        access_token,
        timeout_retryable: config.timeout_retryable,
        retry_after_seconds: config.retry_after_seconds,
        default_currency: config.default_currency.map(Arc::from),
    };

    let app = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/metrics", get(handler::metrics))
        .route("/execute", post(handler::execute))
        .layer(DefaultBodyLimit::max(body_limit))
        .with_state(state);

    let addr = config.server.addr();
    info!("listening on {addr}");

    let tcp_listener = TcpListener::bind(addr).await?;
    let listener = tcp_listener.tap_io(|tcp_stream| {
        if let Err(err) = tcp_stream.set_nodelay(true) {
            tracing::warn!("failed to set TCP_NODELAY: {err}");
        }
    });

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    // axum has drained in-flight requests (so every `host.run` has returned); reject any
    // stragglers and dispose the warm runtime pool before exit.
    host_lifecycle.shutdown();

    info!("server shut down gracefully");
    Ok(())
}

/// Waits for SIGTERM (container stop) or Ctrl+C.
async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c().await.unwrap_or_else(|_err| unreachable!());
    };

    #[cfg(unix)]
    let terminate = async {
        let _ = signal::unix::signal(signal::unix::SignalKind::terminate())
            .unwrap_or_else(|_err| unreachable!())
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = {
        use core::future::pending;
        pending::<()>()
    };

    tokio::select! {
        () = ctrl_c => info!("received Ctrl+C, shutting down"),
        () = terminate => info!("received SIGTERM, shutting down"),
    }
}
