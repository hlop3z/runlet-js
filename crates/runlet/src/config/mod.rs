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
use runlet_core::currency::{CurrencyConfig, CurrencyTable};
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
    /// localhost / LAN targets work for `http`. Never enable in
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
    /// Operator currency policy layered over the built-in ISO 4217 table: `add` (extra codes with
    /// their minor-unit exponent) plus at most one of `allow` / `disable`. Validated at startup by
    /// [`Config::load`]; omit to use the built-in defaults.
    #[serde(default)]
    pub(crate) currencies: Option<CurrencyConfig>,
    /// The resolved form of [`Self::currencies`], filled by [`Config::load`] and handed to the
    /// engine by `boot`. `None` means the built-in defaults.
    #[serde(skip)]
    pub(crate) currency_table: Option<CurrencyTable>,
    /// Directory of `runlet test` case files (`*.json`); a file's key is its relative path
    /// without the extension. Default `tests`.
    #[serde(default = "default_tests_dir")]
    pub(crate) tests_dir: PathBuf,
}

/// serde default for [`Config::tests_dir`].
fn default_tests_dir() -> PathBuf {
    PathBuf::from("tests")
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
            timeout_retryable: default_timeout_retryable(),
            retry_after_seconds: default_retry_after_seconds(),
            default_currency: None,
            currencies: None,
            currency_table: None,
            tests_dir: default_tests_dir(),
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
