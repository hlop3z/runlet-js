//! Centralized structured-error vocabulary for the `/execute` response contract.
//!
//! One definition of the error shape, reused by every layer instead of each
//! hand-rolling its own (see `docs/99-errors.md`). Separation of concerns:
//!
//! - **classify** — each capability derives a [`Fault`] (stable `code` + `retryable` +
//!   `owner`) from its *typed* error, above the "stringify cliff". This module owns the
//!   carrier type, never the per-capability mapping (the `code` constants live with each
//!   capability — `http`).
//! - **transport** — [`api_inband_error_json`] builds the FFI JSON the `http`
//!   capability returns on a transport failure; the JS wrapper forwards it wholesale (HTTP
//!   never throws, §13).
//! - **assemble** — [`ErrorEnvelope`] is the response object the handler serializes
//!   into `{ data, error, meta }`.
//!
//! Deliberately free of any HTTP/axum dependency: status-code policy belongs with the
//! handler, not the vocabulary.

use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

/// *Who* should act on an error — orthogonal to the error category (the layer) and `retryable`
/// (the action). Routes alerts: don't page ops for a developer's bug.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ErrorOwner {
    /// The API client sent a bad request (fix the request).
    Caller,
    /// The script author's code/logic/usage (fix the script).
    Developer,
    /// Infrastructure / a downstream dependency (page ops).
    Operator,
}

impl ErrorOwner {
    /// Parses a lowercase tag string back into an owner. Defaults handled by the caller.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "caller" => Some(Self::Caller),
            "developer" => Some(Self::Developer),
            "operator" => Some(Self::Operator),
            _ => None,
        }
    }
}

/// A classified fault: a stable machine `code`, a retry hint, and a responsible `owner`.
///
/// Derived from a typed error *above the stringify cliff*. Capability-agnostic; the `code`
/// constants live with the capability that owns them.
#[derive(Debug, Clone, Copy)]
pub struct Fault {
    /// Stable `SCREAMING_SNAKE` code, safe for a client to switch on.
    pub code: &'static str,
    /// `true` ⇒ a retry may succeed (transient); `false` ⇒ deterministic.
    pub retryable: bool,
    /// Who should act on this fault.
    pub owner: ErrorOwner,
}

impl Fault {
    /// Builds a fault from a `code`, retry hint, and responsible owner.
    #[must_use]
    pub const fn new(code: &'static str, retryable: bool, owner: ErrorOwner) -> Self {
        Self {
            code,
            retryable,
            owner,
        }
    }
}

/// Serializable `__runlet` tag built from dynamic (caller-owned) string fields.
///
/// For the [`crate::egress::Egress`] port. Borrows `&str`/`&Value` and is not feature-gated (the
/// egress seam is core). Serializes to `{ error, code, retryable, owner, source, details? }` — the
/// shape the engine classifies structurally.
#[derive(Debug, Serialize)]
pub struct DynamicFault<'a> {
    /// Raw cause (the human-readable message — surfaced gated, in `debug.raw`).
    pub error: &'a str,
    /// Stable machine code.
    pub code: &'a str,
    /// Retry hint.
    pub retryable: bool,
    /// Responsible owner (serialized lowercase: `caller`/`developer`/`operator`).
    pub owner: ErrorOwner,
    /// Originating source tag: a fixed tag (`engine`, `io`, …) or a registered capability name.
    pub source: &'a str,
    /// Structured, safe machine context (e.g. `{sqlstate}`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<&'a Value>,
}

/// Last-resort JSON if a [`DynamicFault`] ever fails to serialize.
const FALLBACK_DYNAMIC_FAULT_JSON: &str = r#"{"error":"internal error","code":"INTERNAL","retryable":true,"owner":"operator","source":"engine"}"#;

/// Builds the `__runlet` tag JSON for a [`crate::egress::Egress`] port failure.
///
/// The `code`/`owner` are supplied dynamically rather than from a static per-capability
/// [`Fault`]; the `source` is stamped by the caller (the mux uses the registered name). Produces the
/// `{ error, code, retryable, owner, source, details? }` shape the engine classifies.
#[must_use]
pub fn dynamic_fault_json(fault: &DynamicFault<'_>) -> String {
    serde_json::to_string(fault).unwrap_or_else(|_err| FALLBACK_DYNAMIC_FAULT_JSON.to_owned())
}

/// Coarse category a client branches on (the response `error.type`).
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ErrorCategory {
    /// Caller's fault — the submitted request is invalid.
    Request,
    /// Engine / `QuickJS` level (syntax, timeout, memory, internal).
    Runtime,
    /// Developer code threw an uncaught error.
    Script,
    /// A capability's external dependency failed.
    Capability,
}

/// Where an error originated — the `source` field of both the FFI transport and the
/// response envelope.
///
/// The fixed sources name the box's own layers; every composed capability is
/// [`Capability`](Self::Capability), carrying the name it is registered under (stamped by the
/// capability mux, never chosen by a backend or a script).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorSource {
    /// Request validation, before the engine.
    Request,
    /// The execution engine itself.
    Engine,
    /// The user's `handler` function.
    Handler,
    /// The built-in `http` capability (wire tag `api`).
    Api,
    /// The `$std.io` channel itself — a call naming no registered capability.
    Io,
    /// A composed capability, by its registered name.
    Capability(Arc<str>),
}

/// Wire tag of [`ErrorSource::Io`] — also the `source` the mux stamps on a fault for an
/// unregistered name, so a script-chosen string never becomes a `source`.
pub(crate) const IO_SOURCE: &str = "io";

/// The fixed source tags. A capability may not be registered under one of these names.
pub(crate) const FIXED_SOURCES: [&str; 5] = ["request", "engine", "handler", "api", IO_SOURCE];

impl ErrorSource {
    /// The wire tag (lowercase fixed tag, or the capability's registered name).
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Request => "request",
            Self::Engine => "engine",
            Self::Handler => "handler",
            Self::Api => "api",
            Self::Io => IO_SOURCE,
            Self::Capability(name) => name,
        }
    }

    /// Parses a fixed source tag. `None` for anything else (including capability names, which
    /// only the registry can vouch for).
    pub(crate) fn fixed(value: &str) -> Option<Self> {
        match value {
            "request" => Some(Self::Request),
            "engine" => Some(Self::Engine),
            "handler" => Some(Self::Handler),
            "api" => Some(Self::Api),
            IO_SOURCE => Some(Self::Io),
            _ => None,
        }
    }
}

impl Serialize for ErrorSource {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// In-band `api` transport-error payload (§13): HTTP never throws, so a transport
/// failure is returned as data the script can inspect, not an exception.
#[cfg(feature = "http")]
#[derive(Debug, Serialize)]
struct ApiInbandError {
    /// Always `0` — signals "no HTTP response" (transport failed before a status).
    status: u16,
    /// The structured fault the script can branch on.
    error: InbandFault,
}

/// The `error` object embedded in an [`ApiInbandError`].
#[cfg(feature = "http")]
#[derive(Debug, Serialize)]
struct InbandFault {
    /// Stable machine code.
    code: &'static str,
    /// Retry hint.
    retryable: bool,
    /// Responsible owner.
    owner: ErrorOwner,
    /// Always [`ErrorSource::Api`].
    source: ErrorSource,
    /// Human-safe cause (omitted when absent).
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

/// Last-resort JSON if an [`ApiInbandError`] ever fails to serialize.
#[cfg(feature = "http")]
const FALLBACK_API_JSON: &str = r#"{"status":0,"error":{"code":"HTTP_ERROR","retryable":true,"owner":"operator","source":"api"}}"#;

/// Builds the in-band `api` transport-error JSON: `{ status: 0, error: { … } }`.
///
/// `api` returns this as data so the script can inspect `res.error` without a
/// `try/catch` (§13).
#[cfg(feature = "http")]
pub(crate) fn api_inband_error_json(fault: Fault, message: &str) -> String {
    let payload = ApiInbandError {
        status: 0,
        error: InbandFault {
            code: fault.code,
            retryable: fault.retryable,
            owner: fault.owner,
            source: ErrorSource::Api,
            message: Some(message.to_owned()),
        },
    };
    serde_json::to_string(&payload).unwrap_or_else(|_err| FALLBACK_API_JSON.to_owned())
}

/// Internal-only debug context; gated by `error_debug`. Never surface to end users.
#[derive(Debug, Serialize)]
pub struct ErrorDebug {
    /// JS stack trace, when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
    /// Raw driver/internal cause (may contain secrets/PII — why it's gated).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
}

impl ErrorDebug {
    /// `true` if there is nothing to serialize (so the whole `debug` object is omitted).
    pub(crate) const fn is_empty(&self) -> bool {
        self.stack.is_none() && self.raw.is_none()
    }
}

/// Structured `error.*` object the handler serializes into `{ data, error, meta }`.
///
/// Built only for *system-generated* errors; a developer's `return json(null, x)`
/// payload passes through verbatim and never becomes one of these (D1).
#[derive(Debug, Serialize)]
pub struct ErrorEnvelope {
    /// Coarse category for client branching.
    #[serde(rename = "type")]
    category: ErrorCategory,
    /// Origin of the error.
    source: ErrorSource,
    /// Stable machine code (owned: capability codes round-trip through the JS tag).
    code: String,
    /// Human-safe message — generic per code for capability/internal errors so it never
    /// leaks raw driver text (omitted when absent).
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    /// Retry hint for meshes/clients.
    retryable: bool,
    /// Who should act on the error (alert routing).
    owner: ErrorOwner,
    /// Structured, ungated machine context (e.g. `{sqlstate}` / `{http_status}`).
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<Value>,
    /// Internal-only context; present only when `error_debug` is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    debug: Option<ErrorDebug>,
}

impl ErrorEnvelope {
    /// Creates an envelope with the always-present fields.
    #[must_use]
    pub const fn new(
        category: ErrorCategory,
        source: ErrorSource,
        code: String,
        retryable: bool,
        owner: ErrorOwner,
    ) -> Self {
        Self {
            category,
            source,
            code,
            message: None,
            retryable,
            owner,
            details: None,
            debug: None,
        }
    }

    /// Attaches a human-safe message.
    #[must_use]
    pub fn with_message(mut self, message: String) -> Self {
        self.message = Some(message);
        self
    }

    /// Attaches structured, ungated machine context.
    #[must_use]
    pub fn with_details(mut self, details: Option<Value>) -> Self {
        self.details = details;
        self
    }

    /// Attaches internal-only debug context, dropping it entirely if empty.
    #[must_use]
    pub fn with_debug(mut self, debug: ErrorDebug) -> Self {
        self.debug = if debug.is_empty() { None } else { Some(debug) };
        self
    }

    /// The retry hint — the signal a status-line projection routes on (`true ⇒ 5xx`,
    /// `false ⇒ 4xx`). Status-code *policy* stays with the consumer; this only exposes the
    /// classification the envelope already carries.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        self.retryable
    }

    /// Who should act on the error — selects the specific code *within* the status class,
    /// never the class itself.
    #[must_use]
    pub const fn owner(&self) -> ErrorOwner {
        self.owner
    }

    /// The stable machine code — lets a projection pick a within-class code (e.g. `413`
    /// oversize, `500` `INTERNAL`, `404` unknown script).
    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `source` serializes as a plain string: the fixed tag, or the capability's registered name.
    #[test]
    fn source_serializes_as_tag_or_name() {
        let tag = |source: ErrorSource| {
            serde_json::to_value(source).unwrap_or_else(|_err| unreachable!())
        };
        assert_eq!(tag(ErrorSource::Api), "api");
        assert_eq!(tag(ErrorSource::Io), "io");
        assert_eq!(tag(ErrorSource::Capability(Arc::from("kv"))), "kv");
    }

    /// Every fixed tag round-trips through [`ErrorSource::fixed`]; a capability name does not.
    #[test]
    fn fixed_tags_round_trip() {
        for tag in FIXED_SOURCES {
            let parsed = ErrorSource::fixed(tag).unwrap_or_else(|| unreachable!("{tag}"));
            assert_eq!(parsed.as_str(), tag);
        }
        assert!(ErrorSource::fixed("db").is_none());
    }
}
