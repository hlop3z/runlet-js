//! Per-invocation `HttpTransport` selection: a supplied transport serves `$std.http`, and a
//! deterministic (fixture) transport keeps `$std.http` alive under `Profile::Deterministic`
//! while the clock/entropy prune still applies. A non-deterministic transport never does.

use std::sync::Arc;
use std::time::Duration;

use rquickjs::Runtime;

use super::{ExecOutcome, ExecParams, Profile, run};
use crate::errors::{ErrorOwner, Fault};
use crate::http::{HttpError, HttpRequest, HttpResponse, HttpTransport};

/// Body every successful stub answer carries.
const STUB_BODY: &str = "{\"from\":\"stub\"}";

/// A stub transport: answers every request with `200 STUB_BODY` (or an `HTTP_NO_FIXTURE` error when `fail`), reporting
/// `deterministic` from [`HttpTransport::is_deterministic`].
struct Stub {
    deterministic: bool,
    fail: bool,
}

impl HttpTransport for Stub {
    fn send(&self, _req: &HttpRequest<'_>) -> Result<HttpResponse, HttpError> {
        if self.fail {
            return Err(HttpError::new(
                Fault::new("HTTP_NO_FIXTURE", false, ErrorOwner::Developer),
                "no fixture".into(),
            ));
        }
        Ok(HttpResponse {
            status: 200,
            body: STUB_BODY.into(),
        })
    }

    fn is_deterministic(&self) -> bool {
        self.deterministic
    }
}

/// Runs `script` under `profile` with `api.example.com` allowed and `transport` supplied, and
/// returns the handler's `data` value.
fn run_data(script: &str, profile: Profile, transport: Stub) -> serde_json::Value {
    run_data_with(script, profile, Some(transport))
}

/// Like [`run_data`], but `transport` may be absent (the server's default path).
fn run_data_with(script: &str, profile: Profile, transport: Option<Stub>) -> serde_json::Value {
    let runtime = Runtime::new().expect("runtime");
    let hosts = ["api.example.com".to_owned()];
    let transport: Option<Arc<dyn HttpTransport>> = transport.map(|stub| {
        let shared: Arc<dyn HttpTransport> = Arc::new(stub);
        shared
    });
    let params = ExecParams {
        runtime: &runtime,
        bytecode_cache: None,
        surface: None,
        cache_namespace: None,
        script,
        context_json: "{}",
        timeout: Duration::from_secs(5),
        profile,
        allowed_hosts: &hosts,
        http_transport: transport.as_ref(),
        sys_config: None,
        registry: None,
        enabled_io: &[],
        default_currency: None,
        currency_table: None,
        max_ops: 8,
        max_emit_kind_len: 64,
        log_level: super::LogLevel::Info,
        max_log_entries: 256,
        max_log_entry_bytes: 256 * 1024,
        max_log_total_bytes: 1024 * 1024,
        max_output_size: 0,
        allow_private_targets: false,
        wildcard_hosts_allowed: false,
    };
    let exec = run(&params).expect("engine ran");
    match exec.outcome {
        ExecOutcome::Success(envelope) => {
            let value: serde_json::Value = serde_json::from_str(&envelope).expect("envelope json");
            assert!(value["error"].is_null(), "handler error: {envelope}");
            value["data"].clone()
        }
        ExecOutcome::Error(err) => panic!("engine error: {err:?}"),
    }
}

const fn stub(deterministic: bool) -> Stub {
    Stub {
        deterministic,
        fail: false,
    }
}

const GET_DATA: &str =
    "function handler() { return json($std.http.get(\"https://api.example.com/x\").data); }";

#[test]
fn deterministic_with_fixture_transport_gets_http() {
    let data = run_data(GET_DATA, Profile::Deterministic, stub(true));
    assert_eq!(data, serde_json::json!({"from": "stub"}));
}

#[test]
fn deterministic_with_nondeterministic_transport_has_no_http() {
    let data = run_data(
        "function handler() { return json(typeof $std.http); }",
        Profile::Deterministic,
        stub(false),
    );
    assert_eq!(data, "undefined");
}

#[test]
fn deterministic_still_prunes_clock() {
    let data = run_data(
        "function handler() { return json(typeof $std.datetime.now); }",
        Profile::Deterministic,
        stub(true),
    );
    assert_eq!(data, "undefined");
}

#[test]
fn full_profile_uses_supplied_transport() {
    let data = run_data(GET_DATA, Profile::Full, stub(false));
    assert_eq!(data, serde_json::json!({"from": "stub"}));
}

#[test]
fn transport_error_is_in_band() {
    let data = run_data(
        "function handler() { return json($std.http.get(\"https://api.example.com/x\")); }",
        Profile::Deterministic,
        Stub {
            deterministic: true,
            fail: true,
        },
    );
    assert_eq!(data["status"], 0);
    assert_eq!(data["error"]["code"], "HTTP_NO_FIXTURE");
}

/// The server's default path: no transport supplied, hosts allowed, deterministic profile.
#[test]
fn deterministic_without_transport_has_no_http() {
    let data = run_data_with(
        "function handler() { return json(typeof $std.http); }",
        Profile::Deterministic,
        None,
    );
    assert_eq!(data, "undefined");
}
