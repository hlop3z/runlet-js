//! The network-sending half of `$std.http`, behind the [`HttpTransport`] seam.
//!
//! The core path (`super::inject_http`) keeps the op-count limit, URL parse, scheme allowlist,
//! `allowed_hosts` check, metrics, and in-band error shaping for **every** transport. Everything
//! that touches the network lives here, in [`ReqwestTransport`]: the private-IP/DNS check, the
//! DNS-pinning resolver, redirect validation, timeout, and the response body-size cap.

use std::collections::{BTreeMap, HashSet};
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use reqwest::blocking::Client;
use reqwest::redirect;

use super::{
    HTTP_FALLBACK, HTTP_SSRF_BLOCKED, HttpError, is_host_allowed, is_local_bypass,
    is_scheme_allowed,
};
use crate::errors::{ErrorOwner, Fault};
use crate::ssrf::{self, block_private_ip};

/// Timeout for each HTTP request from JS.
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);

/// Maximum HTTP response body size (10 MiB).
const MAX_RESPONSE_BYTES: usize = 10 * 1024 * 1024;

/// Maximum number of redirects to follow per request.
const MAX_REDIRECTS: usize = 5;

/// Response exceeded the body size cap (deterministic).
const HTTP_BODY_TOO_LARGE: Fault = Fault::new("HTTP_BODY_TOO_LARGE", false, ErrorOwner::Developer);

/// One outbound request, already validated by the core guard (scheme + `allowed_hosts`).
#[derive(Debug, Clone, Copy)]
pub struct HttpRequest<'a> {
    /// HTTP method as the script passed it (`GET`, `POST`, …).
    pub method: &'a str,
    /// Full request URL.
    pub url: &'a str,
    /// Request body (JSON text), empty for none.
    pub body: &'a str,
    /// User headers, protected keys already filtered out.
    pub headers: &'a BTreeMap<String, String>,
}

/// A transport's successful answer: status code plus the raw response body text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response body text.
    pub body: String,
}

/// Sends a validated request and returns the response, or an in-band [`HttpError`].
///
/// The core only checks the URL scheme and `allowed_hosts` before calling a transport. A
/// transport that performs real network I/O therefore owns the private-IP check, DNS pinning and
/// redirect validation itself (as the built-in transport does); fixture transports need none of it.
pub trait HttpTransport: Send + Sync {
    /// Sends `req`. An `Err` becomes the script-visible `{ status: 0, error }` value.
    ///
    /// # Errors
    ///
    /// Returns an [`HttpError`] carrying the classified fault when the request cannot be served.
    fn send(&self, req: &HttpRequest<'_>) -> Result<HttpResponse, HttpError>;

    /// True when responses are a pure function of the request (fixtures).
    fn is_deterministic(&self) -> bool {
        false
    }
}

/// The real network transport: a `reqwest` blocking client with the SSRF guard.
#[derive(Debug)]
pub(crate) struct ReqwestTransport {
    /// Client carrying the redirect policy, DNS-pinning resolver, and timeout.
    client: Client,
    /// The `allowed_hosts` list (for the `host:port` local bypass).
    allowed: Arc<[String]>,
    /// Debug relax: permit private/internal targets.
    allow_private: bool,
}

impl ReqwestTransport {
    /// Builds the client with a redirect policy that re-validates every hop and a resolver that
    /// pins the connect address to the one the SSRF filter passed.
    ///
    /// # Errors
    ///
    /// Returns an error if the `reqwest` client cannot be built.
    pub(crate) fn new(
        allowed_hosts: &[String],
        allow_private: bool,
        wildcard_allowed: bool,
    ) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let allowed: Arc<[String]> = Arc::from(allowed_hosts);
        let redirect_hosts = Arc::clone(&allowed);
        let policy = redirect::Policy::custom(move |attempt| {
            validate_redirect(&redirect_hosts, attempt, allow_private, wildcard_allowed)
        });
        let client = Client::builder()
            .timeout(HTTP_TIMEOUT)
            .redirect(policy)
            // Pin resolution: the address reqwest connects to is the one the SSRF filter passed,
            // closing the DNS-rebinding TOCTOU window between a pre-check and the connect lookup.
            // The resolver also permits the D6 `host:port`-allowlisted local hosts, matching the
            // pre-check.
            .dns_resolver(Arc::new(ssrf::SsrfResolver::with_bypass(
                allow_private,
                Arc::new(bypass_host_set(allowed_hosts)),
            )))
            .build()?;
        Ok(Self {
            client,
            allowed,
            allow_private,
        })
    }
}

impl HttpTransport for ReqwestTransport {
    fn send(&self, req: &HttpRequest<'_>) -> Result<HttpResponse, HttpError> {
        let parsed = reqwest::Url::parse(req.url).map_err(|err| {
            HttpError::new(
                HTTP_SSRF_BLOCKED,
                format!("invalid URL '{}': {err}", req.url),
            )
        })?;
        let host = parsed.host_str().ok_or_else(|| {
            HttpError::new(HTTP_SSRF_BLOCKED, format!("URL has no host: {}", req.url))
        })?;
        let port = parsed.port_or_known_default().unwrap_or(80);
        check_private_target(host, port, &self.allowed, self.allow_private)
            .map_err(|err| HttpError::new(HTTP_SSRF_BLOCKED, err))?;
        execute_http(&self.client, req)
    }

    /// Live network responses are not a pure function of the request.
    fn is_deterministic(&self) -> bool {
        false
    }
}

/// Blocks a private/internal target unless `allowed` names this exact `host:port` (the D6
/// targeted local bypass — the production-safe way to reach a co-located service without the
/// blanket `debug` relax). Resolves DNS.
pub(super) fn check_private_target(
    host: &str,
    port: u16,
    allowed: &[String],
    allow_private: bool,
) -> Result<(), String> {
    if is_local_bypass(host, port, allowed) {
        return Ok(());
    }
    block_private_ip(host, port, allow_private)
}

/// Validates a redirect hop against allowed hosts and private IPs.
fn validate_redirect(
    hosts: &[String],
    attempt: redirect::Attempt<'_>,
    allow_private: bool,
    wildcard_allowed: bool,
) -> redirect::Action {
    if attempt.previous().len() >= MAX_REDIRECTS {
        return attempt.stop();
    }
    let url = attempt.url();
    // Re-check the scheme per hop — a redirect to `file://`/`gopher://`/… is refused here, not
    // left to the client's supported-scheme set.
    if !is_scheme_allowed(url.scheme()) {
        return attempt.stop();
    }
    let host = url.host_str().unwrap_or("");
    let port = url.port_or_known_default().unwrap_or(80);
    if !is_host_allowed(host, port, hosts, wildcard_allowed) {
        return attempt.stop();
    }
    // Honor the D6 local bypass on redirect hops too, so a redirect to an allowlisted co-located
    // `host:port` is followed while every other private target stays blocked.
    if check_private_target(host, port, hosts, allow_private).is_err() {
        return attempt.stop();
    }
    attempt.follow()
}

/// The set of host names that carry an explicit `host:port` entry in `allowed_hosts` (the D6
/// bypass hosts) — passed to the connect-time [`ssrf::SsrfResolver`] so its private-IP filter also
/// permits those hosts, matching the pre-check's bypass. A bare `host` entry contributes nothing.
fn bypass_host_set(allowed: &[String]) -> HashSet<String> {
    allowed
        .iter()
        .filter_map(|entry| {
            let (host, port) = entry.rsplit_once(':')?;
            // Only a numeric-port `host:port` entry is a bypass; a bare host (or an IPv6 literal
            // fragment) is not.
            (port.parse::<u16>().is_ok() && !host.is_empty()).then(|| host.to_lowercase())
        })
        .collect()
}

/// Maps a `reqwest::Error` to a [`Fault`] (docs/99-errors.md).
fn classify(err: &reqwest::Error) -> Fault {
    if err.is_timeout() {
        Fault::new("HTTP_TIMEOUT", true, ErrorOwner::Operator)
    } else if err.is_connect() {
        Fault::new("HTTP_CONNECT", true, ErrorOwner::Operator)
    } else {
        HTTP_FALLBACK
    }
}

/// Classifies a `reqwest` transport error by its predicates.
fn transport_error(err: &reqwest::Error, method: &str, url: &str) -> HttpError {
    HttpError::new(classify(err), format!("HTTP {method} {url}: {err}"))
}

/// Executes an HTTP request over `client`, enforcing the response body-size cap.
fn execute_http(client: &Client, req: &HttpRequest<'_>) -> Result<HttpResponse, HttpError> {
    let method = req.method;
    let url = req.url;
    let req_method: reqwest::Method = method.parse().map_err(|err| {
        HttpError::new(
            HTTP_FALLBACK,
            format!("invalid HTTP method '{method}': {err}"),
        )
    })?;

    let mut request = client.request(req_method, url);

    for (key, val) in req.headers {
        request = request.header(key, val);
    }

    if !req.body.is_empty() {
        request = request
            .header("Content-Type", "application/json")
            .body(req.body.to_owned());
    }

    let response = request
        .send()
        .map_err(|err| transport_error(&err, method, url))?;

    let status = response.status().as_u16();

    // Reject oversized responses before reading into memory.
    if let Some(len) = response.content_length() {
        let size = usize::try_from(len).unwrap_or(usize::MAX);
        if size > MAX_RESPONSE_BYTES {
            return Err(HttpError::new(
                HTTP_BODY_TOO_LARGE,
                format!("response too large: {len} bytes (max {MAX_RESPONSE_BYTES})"),
            ));
        }
    }

    let body = response.text().map_err(|err| {
        HttpError::new(
            HTTP_FALLBACK,
            format!("failed to read response body: {err}"),
        )
    })?;

    // Post-read check (Content-Length can lie or be absent).
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(HttpError::new(
            HTTP_BODY_TOO_LARGE,
            format!(
                "response too large: {} bytes (max {MAX_RESPONSE_BYTES})",
                body.len()
            ),
        ));
    }

    Ok(HttpResponse { status, body })
}
