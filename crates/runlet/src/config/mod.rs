//! Server configuration loaded from an optional `config.json` file.
//!
//! The HTTP front's own config: bind address, the `/execute` auth gate, and the script/
//! module directories — plus the embedded [`EngineConfig`] sandbox limits owned by
//! `runlet-core`. All fields have sensible defaults; a missing file starts with defaults.
//!
//! Size fields accept human-readable strings: `"8mb"`, `"256kb"`, `"1gb"`,
//! or plain numbers in bytes: `8388608`.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use runlet_core::config::EngineConfig;
use serde::Deserialize;

/// Boot-time safety gates and the file/env load path — see [`Config::check_exposure`] and
/// [`Config::load`].
mod guards;

/// Default `Retry-After` delay (seconds) attached to a retryable `503`/`500` when no
/// circuit-breaker cool-down applies (the box runs no breaker of its own, so this is the usual
/// value). A short floor: the status already says "retry", the header only bounds the
/// backoff — a generic worker adds its own jitter on top.
const DEFAULT_RETRY_AFTER_SECONDS: u32 = 1;

/// Top-level configuration. `Default` is hand-written (not derived) so the two policy fields that
/// must not default to their type-zero — `timeout_retryable` (default `true`) and
/// `retry_after_seconds` (default [`DEFAULT_RETRY_AFTER_SECONDS`]) — carry the intended value both
/// in Rust (`Config::default()`) and via serde (a missing key falls back to this same `Default`).
/// Every other field keeps its secure/empty zero (`error_debug: false`, `access_token: None`, …).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent operator on/off switches (debug, error_debug, allow_unauthenticated, \
              assert_network_isolation, timeout_retryable), not a state machine — a two-variant enum per flag would obscure \
              the flat JSON config contract"
)]
pub(crate) struct Config {
    /// Local-dev switch. When `true`, the SSRF private-IP block is relaxed so
    /// localhost / LAN targets (e.g. `MinIO`) work for `s3` and `api`. Never enable in
    /// production — it removes the guard against internal/local targets.
    pub(crate) debug: bool,
    /// Include `error.debug` (stack traces + raw driver causes) in responses. Default
    /// `false` (secure by default): the raw cause can carry internal hostnames / driver
    /// detail, so an operator running purely internally opts *in* to the verbosity. The
    /// `trace_id` is always present and the raw cause is always logged server-side, so
    /// support can correlate without leaking detail across the boundary. Kept separate from
    /// `debug` (which only relaxes the SSRF guard) so the two don't entangle.
    pub(crate) error_debug: bool,
    /// Server configuration.
    pub(crate) server: ServerConfig,
    /// JS engine sandbox limits.
    pub(crate) engine: EngineConfig,
    /// Directory of registered scripts (`*.js`), loaded once at startup; a script's
    /// key is its relative path without the extension (`acme/billing/pricing.js` →
    /// `acme/billing/pricing`). Omit to disable execute-by-key (`key` requests then
    /// fail with `SCRIPT_NOT_FOUND`).
    pub(crate) scripts_dir: Option<PathBuf>,
    /// Directory of injectable ES modules (`*.js` / `*.mjs`), loaded once at startup; a
    /// module's specifier is its relative path without the extension (`acme/pricing.mjs`
    /// → `acme/pricing`). A handler `import`s them by that specifier. Omit to disable
    /// `import` (any `import` of a module then fails to resolve).
    pub(crate) modules_dir: Option<PathBuf>,
    /// Shared-secret bearer token gating `/execute`. When set, a request must carry
    /// `Authorization: Bearer <token>` (constant-time compared) or it is rejected `401
    /// UNAUTHORIZED`. `/health` and `/metrics` stay open (probe/scrape paths). This is
    /// defense in depth behind the gateway, not a replacement for it — the `/execute` caller
    /// is fully trusted (it supplies credentials), so an unauthenticated reachable port is a
    /// full compromise. Omit only when auth is genuinely terminated upstream (see
    /// `allow_unauthenticated`).
    #[serde(default)]
    pub(crate) access_token: Option<String>,
    /// Explicit acknowledgement that `/execute` may run without a token on a non-loopback
    /// bind (auth handled by an upstream gateway/mesh). Default `false`: the box **refuses to
    /// start** on a non-loopback address when no `access_token` is set, so a misconfigured
    /// deployment fails closed instead of silently exposing an unauthenticated executor. A
    /// loopback bind never needs this.
    #[serde(default)]
    pub(crate) allow_unauthenticated: bool,
    /// Operator assertion that this bind is reachable **only** through the gateway (enforced out of
    /// band, e.g. by a k8s `NetworkPolicy`). Required to run an SSRF relaxation (`debug` or
    /// `engine.allow_wildcard_hosts`) on a non-loopback bind — see [`Config::check_exposure`].
    #[serde(default)]
    pub(crate) assert_network_isolation: bool,
    /// Distributed-tracing + structured-logging config (the `telemetry` block). Off by default:
    /// with no `otlp_endpoint` the box emits structured JSON logs only (no OTLP export). See
    /// `telemetry.rs`.
    #[serde(default)]
    pub(crate) telemetry: TelemetryConfig,
    /// `POST /batch` fan-out caps (the `batch` block): the maximum item count and the combined-input
    /// / total-response byte bounds. Always present with modest defaults; the endpoint is additive
    /// (a request that never calls `/batch` is unaffected). See `docs/design` (batch-execute-endpoint).
    #[serde(default)]
    pub(crate) batch: BatchConfig,
    /// Whether a wall-clock `TIMEOUT` is classified retryable (default `true`). The box cannot tell
    /// a slow dependency (retrying helps) from a slow algorithm (retrying wastes budget), so this is
    /// an operator knob: `true` projects `TIMEOUT` to a `503` (retry, the retry ladder bounds a
    /// runaway), `false` to a `422` (park). Governs **only** `TIMEOUT`; `MEMORY_LIMIT` and the
    /// op-count cap are deterministic for a given `(script, input)` and stay non-retryable (`422`)
    /// regardless. Flip it `false` for compute-heavy deterministic workloads.
    #[serde(default = "default_timeout_retryable")]
    pub(crate) timeout_retryable: bool,
    /// Seconds advertised in the `Retry-After` header on a retryable `503`/`500` when no
    /// circuit-breaker cool-down applies. Default [`DEFAULT_RETRY_AFTER_SECONDS`].
    #[serde(default = "default_retry_after_seconds")]
    pub(crate) retry_after_seconds: u32,
    /// Operator-global default currency for `$` / `money` construction — the last level of the
    /// three-level cascade (explicit arg → per-request `config.currency` → this). An ISO 4217 code
    /// (e.g. `"USD"`). Omit to leave money construction currency-less: a `$("19.99")` with no
    /// per-request currency then throws a plain-language error asking for one.
    #[serde(default)]
    pub(crate) default_currency: Option<String>,
}

/// serde default for [`Config::timeout_retryable`] — retry a timeout unless the operator opts out.
const fn default_timeout_retryable() -> bool {
    true
}

/// serde default for [`Config::retry_after_seconds`].
const fn default_retry_after_seconds() -> u32 {
    DEFAULT_RETRY_AFTER_SECONDS
}

impl Default for Config {
    fn default() -> Self {
        Self {
            debug: false,
            error_debug: false,
            server: ServerConfig::default(),
            engine: EngineConfig::default(),
            scripts_dir: None,
            modules_dir: None,
            access_token: None,
            allow_unauthenticated: false,
            assert_network_isolation: false,
            telemetry: TelemetryConfig::default(),
            batch: BatchConfig::default(),
            timeout_retryable: default_timeout_retryable(),
            retry_after_seconds: default_retry_after_seconds(),
            default_currency: None,
        }
    }
}

/// `POST /batch` fan-out caps (the `batch` block). Bounds both the request (item count +
/// combined input bytes) and the response (total bytes), so a batch can neither be admitted
/// oversize nor buffer an unbounded response (design D3/D6). Plain byte counts (not the
/// human-readable size strings the engine block uses) — these are HTTP-layer request/response
/// bounds, not engine sandbox limits.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default)]
#[expect(
    clippy::struct_field_names,
    reason = "the `max_` prefix is the stable JSON config key contract (max_items / max_input_bytes / max_response_bytes / max_shared_bytes)"
)]
pub(crate) struct BatchConfig {
    /// Maximum items in one batch; a larger batch is rejected whole (`400`). Kept modest so a batch's
    /// worst-case pool hold time stays bounded (design D3). Default `25`. The optional `before`/`after`
    /// lifecycle phases do NOT consume item slots (design RQ3) — they are fixed per-batch overhead.
    pub(crate) max_items: usize,
    /// Maximum combined input bytes (Σ script + context over all items); an oversize batch body is
    /// rejected whole (`400`) before any item is admitted. Default `4 MiB`.
    pub(crate) max_input_bytes: usize,
    /// Maximum total response bytes while assembling `results`; an item that would push the running
    /// total past this is truncated to a classified size-limit error envelope rather than buffered
    /// (design D6). Default `8 MiB`.
    pub(crate) max_response_bytes: usize,
    /// Maximum serialized bytes of the immutable shared context built by the `before` phase (design
    /// RQ3/D4). A shared context exceeding this aborts the batch as a `before`-phase barrier failure
    /// (non-200, no items run), never a per-item clamp. Default `4 MiB` (mirrors `max_input_bytes`,
    /// since the shared context is input-shaped data handed read-only to every item).
    pub(crate) max_shared_bytes: usize,
}

impl Default for BatchConfig {
    fn default() -> Self {
        Self {
            max_items: 25,
            max_input_bytes: 4 * 1024 * 1024,
            max_response_bytes: 8 * 1024 * 1024,
            max_shared_bytes: 4 * 1024 * 1024,
        }
    }
}

/// Distributed-tracing config (the `telemetry` block). Metrics stay Prometheus PULL; this block
/// governs only trace export + the log/service name. Tracing is enabled iff `otlp_endpoint` is set.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub(crate) struct TelemetryConfig {
    /// OTLP/gRPC collector endpoint (e.g. `http://localhost:4317`). `None` (default) ⇒ tracing
    /// disabled; the box still emits structured JSON logs to stdout. Plaintext by default (a
    /// local/in-pod collector terminates TLS to the backend, not the box).
    pub(crate) otlp_endpoint: Option<String>,
    /// Sampling ratio in `[0.0, 1.0]` for box-started root spans (a parent `traceparent` decision
    /// is always honored). Default `1.0` — sample every self-rooted trace.
    pub(crate) sample_ratio: f64,
    /// `service.name` resource attribute reported to the collector. Default `runlet`.
    pub(crate) service_name: String,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            otlp_endpoint: None,
            sample_ratio: 1.0,
            service_name: "runlet".to_owned(),
        }
    }
}

/// HTTP server settings.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub(crate) struct ServerConfig {
    /// Address to bind to.
    pub(crate) host: IpAddr,
    /// Port to listen on.
    pub(crate) port: u16,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 3000,
        }
    }
}

impl ServerConfig {
    /// Returns the socket address from host + port.
    pub(crate) const fn addr(&self) -> SocketAddr {
        SocketAddr::new(self.host, self.port)
    }
}

/// Parses a truthy environment-variable value (case-insensitive, whitespace-trimmed): `1`, `true`,
/// `yes`, or `on`. Everything else — including the empty string and `0`/`false` — is falsey, so a
/// stray or unset variable never silently unlocks the exposure guard.
fn is_truthy(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

#[cfg(test)]
mod tests;
