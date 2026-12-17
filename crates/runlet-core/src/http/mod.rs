//! Controlled `http` HTTP client for the `QuickJS` sandbox.
//!
//! JS API: `http.get/post/put/patch/delete(url, ...)`
//! Access controlled per-request via `allowed_hosts`.
//! Each call is metered in `HttpMetric` for auditing.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;
use std::time::Instant;

use rquickjs::{Ctx, Function, Value as JsValue};
use serde::Serialize;

use crate::errors::{self, ErrorOwner, Fault};
use crate::sandbox::{self, Collector};

mod transport;

pub(crate) use transport::ReqwestTransport;
pub use transport::{HttpRequest, HttpResponse, HttpTransport};

/// Headers users cannot override.
const PROTECTED_HEADERS: &[&str] = &[
    "content-type",
    "content-length",
    "host",
    "transfer-encoding",
];

/// JS wrapper — loaded from `src/js/http.js` at compile time.
const HTTP_WRAPPER: &str = include_str!("../js/http.js");

/// Fallback fault for an HTTP transport error with no specific predicate.
const HTTP_FALLBACK: Fault = Fault::new("HTTP_ERROR", true, ErrorOwner::Operator);
/// Per-execution op budget exhausted before the request.
const HTTP_OP_LIMIT: Fault = Fault::new("HTTP_OP_LIMIT", false, ErrorOwner::Developer);
/// URL rejected by the SSRF guard / `allowed_hosts` (deterministic) — the script chose it.
const HTTP_SSRF_BLOCKED: Fault = Fault::new("HTTP_SSRF_BLOCKED", false, ErrorOwner::Developer);

/// An HTTP error carrying its classified [`Fault`] plus the raw message.
///
/// Unlike a *throwing* capability, `http` never throws (§13): the closure turns this into an
/// **in-band** `{ status: 0, error }` value the script inspects.
#[derive(Debug)]
pub struct HttpError {
    /// Classified code + retry hint.
    pub fault: Fault,
    /// Raw message.
    pub message: String,
}

impl HttpError {
    /// Builds an error with an explicit fault.
    #[must_use]
    pub const fn new(fault: Fault, message: String) -> Self {
        Self { fault, message }
    }
}

/// Metric recorded for each HTTP request.
#[derive(Debug, Clone, Serialize)]
pub struct HttpMetric {
    /// HTTP method.
    method: String,
    /// Host only (no path/query — privacy).
    host: String,
    /// Status code (0 if blocked/failed).
    status: u16,
    /// Request body size in bytes.
    request_bytes: usize,
    /// Response body size in bytes.
    response_bytes: usize,
    /// Duration in microseconds.
    duration_us: u128,
}

impl HttpMetric {
    /// Operation duration in microseconds (for the per-capability latency histogram).
    #[must_use]
    pub const fn duration_us(&self) -> u128 {
        self.duration_us
    }
}

/// Injects the `http` global over `transport` and returns a metrics collector.
///
/// The op-count limit, URL parse, scheme allowlist, and `allowed_hosts` check run here for every
/// transport, so a request to an unlisted host never reaches `transport`. The private-IP/DNS
/// check is the real transport's job (it resolves DNS), so `allow_private` is honoured by the
/// transport the caller built, not here.
///
/// # Errors
///
/// Returns an error if registration or JS eval fails.
#[expect(
    clippy::too_many_arguments,
    reason = "the guard inputs plus the pluggable transport; mirrors the engine's exec params"
)]
pub fn inject_http(
    qctx: &Ctx<'_>,
    allowed_hosts: &[String],
    max_ops: usize,
    _allow_private: bool,
    wildcard_allowed: bool,
    transport: Arc<dyn HttpTransport>,
) -> Result<Collector<HttpMetric>, Box<dyn Error + Send + Sync>> {
    let hosts = Arc::new(allowed_hosts.to_vec());
    let metrics = sandbox::new_collector();

    let closure_hosts = Arc::clone(&hosts);
    let closure_metrics = Arc::clone(&metrics);

    let http_fn = Function::new(
        qctx.clone(),
        move |method: String, url: String, body: String, headers_json: String| -> String {
            if let Err(err) = sandbox::check_op_limit(&closure_metrics, max_ops) {
                return errors::api_inband_error_json(HTTP_OP_LIMIT, &err);
            }

            let start = Instant::now();

            let host = match validate_url(&url, &closure_hosts, wildcard_allowed) {
                Ok((validated_host, _port)) => validated_host,
                Err(err) => {
                    let mctx = MetricCtx {
                        method: &method,
                        host: &extract_host(&url),
                        request_bytes: body.len(),
                        start,
                    };
                    sandbox::record(&closure_metrics, mctx.finish(0, 0));
                    return errors::api_inband_error_json(HTTP_SSRF_BLOCKED, &err);
                }
            };

            let mctx = MetricCtx {
                method: &method,
                host: &host,
                request_bytes: body.len(),
                start,
            };

            let headers = parse_headers(&headers_json);
            let request = HttpRequest {
                method: &method,
                url: &url,
                body: &body,
                headers: &headers,
            };

            match transport
                .send(&request)
                .and_then(|resp| format_response(&resp))
            {
                Ok((status, response_bytes, json)) => {
                    sandbox::record(&closure_metrics, mctx.finish(status, response_bytes));
                    json
                }
                Err(http_err) => {
                    sandbox::record(&closure_metrics, mctx.finish(0, 0));
                    errors::api_inband_error_json(http_err.fault, &http_err.message)
                }
            }
        },
    )?
    .with_name("__http")?;

    qctx.globals().set("__http", http_fn)?;

    let wrapper: JsValue<'_> = qctx.eval(HTTP_WRAPPER)?;
    drop(wrapper);

    Ok(metrics)
}

/// Shapes a transport response into the FFI JSON `{"status":N,"body":"..."}`. Returns
/// `(status, response_bytes, json)`.
fn format_response(resp: &HttpResponse) -> Result<(u16, usize, String), HttpError> {
    let escaped_body = serde_json::to_string(&resp.body).map_err(|err| {
        HttpError::new(
            HTTP_FALLBACK,
            format!("failed to serialize response: {err}"),
        )
    })?;
    let status = resp.status;
    Ok((
        status,
        resp.body.len(),
        format!("{{\"status\":{status},\"body\":{escaped_body}}}"),
    ))
}

// -- Helpers ----------------------------------------------------------------

/// Context for building an `HttpMetric` with only 3 fields varying.
struct MetricCtx<'a> {
    /// HTTP method.
    method: &'a str,
    /// Host.
    host: &'a str,
    /// Request body size.
    request_bytes: usize,
    /// Timer start.
    start: Instant,
}

impl MetricCtx<'_> {
    /// Builds the final metric with response info.
    fn finish(&self, status: u16, response_bytes: usize) -> HttpMetric {
        HttpMetric {
            method: self.method.into(),
            host: self.host.into(),
            status,
            request_bytes: self.request_bytes,
            response_bytes,
            duration_us: self.start.elapsed().as_micros(),
        }
    }
}

// -- URL validation ---------------------------------------------------------

/// The only request schemes the guard ever permits. Enforced explicitly (not left to the
/// client's supported-scheme set) so a cross-protocol target — `file`, `gopher`, `ftp`,
/// `data`, … — is a deterministic block on the initial URL and on every redirect hop.
const ALLOWED_SCHEMES: &[&str] = &["http", "https"];

/// Returns `true` if the URL scheme is one the guard permits (`http`/`https`). The `url`
/// crate lowercases the scheme during parsing, so an exact compare suffices.
fn is_scheme_allowed(scheme: &str) -> bool {
    ALLOWED_SCHEMES.contains(&scheme)
}

/// Validates URL: checks the scheme allowlist and allowed hosts. Returns `(host, port)` on
/// success. The private-IP block is not checked here — it resolves DNS, so it belongs to the real
/// transport ([`ReqwestTransport`]).
fn validate_url(
    url: &str,
    allowed: &[String],
    wildcard_allowed: bool,
) -> Result<(String, u16), String> {
    let parsed = reqwest::Url::parse(url).map_err(|err| format!("invalid URL '{url}': {err}"))?;

    if !is_scheme_allowed(parsed.scheme()) {
        return Err(format!(
            "scheme '{}' is not allowed (only http/https)",
            parsed.scheme()
        ));
    }

    let host = parsed
        .host_str()
        .ok_or_else(|| format!("URL has no host: {url}"))?;

    let port = parsed.port_or_known_default().unwrap_or(80);
    if !is_host_allowed(host, port, allowed, wildcard_allowed) {
        return Err(format!("host '{host}' is not in allowed_hosts"));
    }

    Ok((host.into(), port))
}

/// Returns `true` if the host is in the allowed list. An entry may be a bare `host` (matches that
/// host on any port) or a `host:port` (matches only that exact target — the D6 targeted local
/// allowlist form). The wildcard `*` matches every host **only** when `wildcard_allowed` is set —
/// otherwise it is treated as a literal (and so matches nothing), because `*` collapses the host
/// layer down to the IP filter alone and is only safe as an explicit operator opt-in (never in
/// debug/private mode). See `EngineConfig::allow_wildcard_hosts`.
fn is_host_allowed(host: &str, port: u16, allowed: &[String], wildcard_allowed: bool) -> bool {
    if wildcard_allowed && allowed.iter().any(|ah| ah == "*") {
        return true;
    }
    let host_lower = host.to_lowercase();
    let host_port = format!("{host_lower}:{port}");
    allowed
        .iter()
        .any(|ah| ah.to_lowercase() == host_lower || ah.to_lowercase() == host_port)
}

/// Returns `true` when `allowed` names this exact `host:port` — the D6 targeted local bypass: an
/// explicitly-allowlisted local target skips the private-IP block for that one host:port (all other
/// guards still apply), so reaching a co-located service (`localhost:8000`) is production-safe
/// without the blanket `debug` relax. A bare `host` entry never grants the bypass.
fn is_local_bypass(host: &str, port: u16, allowed: &[String]) -> bool {
    let host_port = format!("{}:{port}", host.to_lowercase());
    allowed.iter().any(|ah| ah.to_lowercase() == host_port)
}

/// Extracts the host from a URL (privacy: no path/query). Used for metrics only.
fn extract_host(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(String::from))
        .unwrap_or_else(|| "unknown".into())
}

// -- Headers ----------------------------------------------------------------

/// Parses user headers JSON, filtering out protected keys (case-insensitive).
fn parse_headers(headers_json: &str) -> BTreeMap<String, String> {
    if headers_json.is_empty() {
        return BTreeMap::new();
    }

    serde_json::from_str::<BTreeMap<String, String>>(headers_json)
        .unwrap_or_default()
        .into_iter()
        .filter(|(key, _)| !PROTECTED_HEADERS.contains(&key.to_lowercase().as_str()))
        .collect()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod transport_tests;
