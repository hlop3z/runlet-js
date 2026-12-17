use super::{ExecOutcome, ExecParams, Profile, run};
use crate::capability::{
    CapabilityDef, CapabilityRegistry, RegistryError, SsrfPolicy, Target, TargetExtractor, Trust,
};
use crate::egress::{Egress, EgressError};
use rquickjs::Runtime;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A stub egress: action `"fail"` returns a retryable `BACKEND_DOWN` error; anything else echoes the
/// payload back wrapped in `{"echoed": …}` (valid JSON, since the wrapper stringified it).
struct EchoEgress;

impl Egress for EchoEgress {
    fn call(&self, _name: &str, action: &str, payload_json: &str) -> Result<String, EgressError> {
        if action == "fail" {
            return Err(EgressError::new("BACKEND_DOWN", "backend unreachable").retryable());
        }
        Ok(format!("{{\"echoed\":{payload_json}}}"))
    }
}

/// An egress that flips a shared flag when reached and replies with a fixed marker — proves
/// whether the mux dispatched to the backend or blocked before it.
struct RecordingEgress {
    /// Set to `true` the first time [`Egress::call`] runs.
    called: Arc<AtomicBool>,
    /// Fixed JSON reply on success.
    reply: String,
}

impl Egress for RecordingEgress {
    fn call(&self, _name: &str, _action: &str, _payload_json: &str) -> Result<String, EgressError> {
        self.called.store(true, Ordering::Relaxed);
        Ok(self.reply.clone())
    }
}

/// A `ScriptControlled` policy whose extractor reads `payload.host` (port 80), with an empty
/// allowlist so only the private-IP block decides.
fn host_policy() -> SsrfPolicy {
    let extractor: Arc<TargetExtractor> = Arc::new(|payload: &str| {
        let value: serde_json::Value =
            serde_json::from_str(payload).map_err(|err| err.to_string())?;
        let host = value
            .get("host")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "missing host".to_owned())?;
        Ok(Some(Target {
            host: host.to_owned(),
            port: 80,
        }))
    });
    SsrfPolicy::new(Arc::from(Vec::<String>::new()), extractor)
}

/// The registry wiring for a test run: an optional registry plus the enabled capability names
/// (bundled to keep [`params`] within the argument-count lint).
#[derive(Clone, Copy)]
struct Reg<'a> {
    /// The host's composed registry, or `None` for a capability-free run.
    registry: Option<&'a CapabilityRegistry>,
    /// Registered names whose wrappers to inject for this request.
    enabled: &'a [&'a str],
}

impl<'a> Reg<'a> {
    /// No registry and no enabled names (a capability-free run).
    const NONE: Reg<'static> = Reg {
        registry: None,
        enabled: &[],
    };

    /// A registry with the given enabled names.
    const fn new(registry: &'a CapabilityRegistry, enabled: &'a [&'a str]) -> Self {
        Self {
            registry: Some(registry),
            enabled,
        }
    }
}

/// Builds `ExecParams` for the no-capability build with a registry wiring.
fn params<'a>(
    runtime: &'a Runtime,
    script: &'a str,
    profile: Profile,
    reg: Reg<'a>,
) -> ExecParams<'a> {
    ExecParams {
        runtime,
        bytecode_cache: None,
        surface: None,
        cache_namespace: None,
        script,
        context_json: "{\"n\":7}",
        timeout: Duration::from_secs(5),
        profile,
        sys_config: None,
        registry: reg.registry,
        enabled_io: reg.enabled,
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
    }
}

/// A registry with one `OperatorSupplied` def named `name` bound to `backend` (no JS wrapper —
/// tests drive it through `$std.io.call` directly).
fn one(name: &str, backend: Arc<dyn Egress>) -> CapabilityRegistry {
    let def = CapabilityDef::new(name, "", "", Trust::OperatorSupplied).with_backend(backend);
    CapabilityRegistry::build(vec![def]).unwrap_or_else(|_err| unreachable!())
}

/// Runs `script` and returns the success JSON, failing the test on a non-success outcome.
fn run_ok(params: &ExecParams<'_>) -> String {
    let exec = run(params).unwrap_or_else(|_err| unreachable!());
    let ExecOutcome::Success(json) = exec.outcome else {
        unreachable!("expected a success outcome");
    };
    json
}

/// A successful `io.call` to a registered, enabled capability returns its backend's JSON.
#[test]
fn resource_call_returns_backend_json() {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let script =
        "function handler(ctx) { return json($std.io.call('orders', 'ping', { x: ctx.n })); }";
    let reg = one("orders", Arc::new(EchoEgress));
    let json = run_ok(&params(
        &runtime,
        script,
        Profile::Full,
        Reg::new(&reg, &["orders"]),
    ));
    assert!(
        json.contains("echoed"),
        "backend JSON flows to the script: {json}"
    );
    assert!(
        json.contains("\"x\":7"),
        "the payload round-tripped: {json}"
    );
}

/// Runs `script` against a registry where `orders` and `secret` are registered (both backed by
/// [`EchoEgress`]) and only `orders` is enabled; returns the uncaught error's serialized envelope.
fn uncaught_envelope(script: &str) -> serde_json::Value {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let orders = CapabilityDef::new("orders", "", "", Trust::OperatorSupplied)
        .with_backend(Arc::new(EchoEgress));
    let secret = CapabilityDef::new("secret", "", "", Trust::OperatorSupplied)
        .with_backend(Arc::new(EchoEgress));
    let reg = CapabilityRegistry::build(vec![orders, secret]).unwrap_or_else(|_err| unreachable!());
    let exec = run(&params(
        &runtime,
        script,
        Profile::Full,
        Reg::new(&reg, &["orders"]),
    ))
    .unwrap_or_else(|_err| unreachable!());
    let ExecOutcome::Error(err) = exec.outcome else {
        unreachable!("expected an error outcome");
    };
    serde_json::to_value(err.into_envelope(false, false)).unwrap_or_else(|_err| unreachable!())
}

/// An `EgressError` classifies as a capability error whose `source` is the registered name the
/// mux routed to (the backend cannot choose it), with the generic message.
#[test]
fn resource_error_classifies_as_capability() {
    let env = uncaught_envelope(
        "function handler() { return json($std.io.call('orders', 'fail', {})); }",
    );
    assert_eq!(env["type"], "capability", "{env}");
    assert_eq!(env["source"], "orders", "{env}");
    assert_eq!(env["code"], "BACKEND_DOWN", "{env}");
    assert_eq!(env["retryable"], true, "{env}");
    assert_eq!(env["message"], "capability request failed", "{env}");
}

/// A mux fault (registered but not enabled) classifies as a capability error under that name.
#[test]
fn not_enabled_fault_is_capability_error() {
    let env =
        uncaught_envelope("function handler() { return json($std.io.call('secret', 'q', {})); }");
    assert_eq!(env["type"], "capability", "{env}");
    assert_eq!(env["source"], "secret", "{env}");
    assert_eq!(env["code"], "RESOURCE_NOT_FOUND", "{env}");
    assert_eq!(env["owner"], "developer", "{env}");
}

/// A call naming no registered capability uses the fixed `io` source — the script-chosen
/// string never becomes a `source`.
#[test]
fn unregistered_name_uses_io_source() {
    let env =
        uncaught_envelope("function handler() { return json($std.io.call('nope', 'q', {})); }");
    assert_eq!(env["type"], "capability", "{env}");
    assert_eq!(env["source"], "io", "{env}");
    assert_eq!(env["code"], "RESOURCE_NOT_FOUND", "{env}");
}

/// A hand-thrown tag naming neither a fixed source nor a registered capability is a script error.
#[test]
fn unknown_tag_source_is_script_error() {
    let env = uncaught_envelope(
        "function handler() { var e = new Error('x'); \
            e.__runlet = { error: 'x', code: 'X', retryable: false, source: 'db' }; throw e; }",
    );
    assert_eq!(env["type"], "script", "{env}");
    assert_eq!(env["source"], "handler", "{env}");
}

/// A capability may not be registered under a fixed source tag.
#[test]
fn reserved_name_is_rejected() {
    let def = CapabilityDef::new("io", "", "", Trust::OperatorSupplied)
        .with_backend(Arc::new(EchoEgress));
    assert!(
        matches!(
            CapabilityRegistry::build(vec![def]),
            Err(RegistryError::ReservedName(_))
        ),
        "a fixed source tag must not be registrable as a capability name"
    );
}

/// Under `Profile::Deterministic` the mux is withheld: `$std.io` is undefined even when a
/// capability is registered and enabled (the boundary is enforced by the engine, not the caller).
#[test]
fn resource_withheld_under_deterministic_profile() {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let script = "function handler() { return json(typeof $std.io); }";
    let reg = one("orders", Arc::new(EchoEgress));
    let json = run_ok(&params(
        &runtime,
        script,
        Profile::Deterministic,
        Reg::new(&reg, &["orders"]),
    ));
    assert!(
        json.contains("undefined"),
        "io withheld under deterministic: {json}"
    );
}

/// D9/1.7: under the deterministic profile the ambient nondeterministic authorities are
/// *removed* (`typeof === "undefined"`), not stubbed — a stub would report `"function"`, and
/// a present-but-gated authority is one refactor from being un-gated.
#[test]
fn deterministic_profile_removes_ambient_authority() {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let script = "function handler() { return json({ \
            random: typeof Math.random, \
            dateNow: typeof Date.now }); }";
    let json = run_ok(&params(&runtime, script, Profile::Deterministic, Reg::NONE));
    assert!(
        json.contains("\"random\":\"undefined\""),
        "Math.random removed: {json}"
    );
    assert!(
        json.contains("\"dateNow\":\"undefined\""),
        "Date.now removed: {json}"
    );
}

/// A registered def's wrapper is injected only when its name is enabled; an unregistered /
/// disabled name has no global (`typeof x === "undefined"`).
#[test]
fn registered_wrapper_injected_only_when_enabled() {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let wrapper =
        "globalThis.widget = { ping: function () { return $std.io.call('widget', 'ping', {}); } };";
    let egress: Arc<dyn Egress> = Arc::new(EchoEgress);
    let def =
        CapabilityDef::new("widget", wrapper, "", Trust::OperatorSupplied).with_backend(egress);
    let reg = CapabilityRegistry::build(vec![def]).unwrap_or_else(|_err| unreachable!());
    let script =
        "function handler() { return json({ widget: typeof widget, missing: typeof gadget }); }";
    let json = run_ok(&params(
        &runtime,
        script,
        Profile::Full,
        Reg::new(&reg, &["widget"]),
    ));
    assert!(
        json.contains("\"widget\":\"object\""),
        "enabled wrapper is present: {json}"
    );
    assert!(
        json.contains("\"missing\":\"undefined\""),
        "unregistered name is absent: {json}"
    );
}

/// D3 enable gate: an `io.call` to a registered name that is not enabled for this invocation is
/// rejected with `RESOURCE_NOT_FOUND` before its backend is ever reached.
#[test]
fn unlisted_name_is_rejected_before_egress() {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let called = Arc::new(AtomicBool::new(false));
    let backend: Arc<dyn Egress> = Arc::new(RecordingEgress {
        called: Arc::clone(&called),
        reply: "{}".to_owned(),
    });
    let script = "function handler() { \
            try { $std.io.call('secret', 'query', {}); return json('no throw'); } \
            catch (e) { return json(e.__runlet ? e.__runlet.code : 'untagged'); } }";
    // `secret` is registered but only `orders` is enabled; the script asks for `secret`.
    let orders = CapabilityDef::new("orders", "", "", Trust::OperatorSupplied)
        .with_backend(Arc::new(EchoEgress));
    let secret =
        CapabilityDef::new("secret", "", "", Trust::OperatorSupplied).with_backend(backend);
    let reg = CapabilityRegistry::build(vec![orders, secret]).unwrap_or_else(|_err| unreachable!());
    let json = run_ok(&params(
        &runtime,
        script,
        Profile::Full,
        Reg::new(&reg, &["orders"]),
    ));
    assert!(
        json.contains("RESOURCE_NOT_FOUND"),
        "an unlisted name is rejected: {json}"
    );
    assert!(
        !called.load(Ordering::Relaxed),
        "the backend must never be reached for a name not enabled"
    );
}

/// D1: two defs sharing a name are rejected at build time, before any request.
#[test]
fn duplicate_registration_is_rejected() {
    let first = CapabilityDef::new("db", "", "", Trust::OperatorSupplied)
        .with_backend(Arc::new(EchoEgress));
    let second = CapabilityDef::new("db", "", "", Trust::OperatorSupplied)
        .with_backend(Arc::new(EchoEgress));
    assert!(
        matches!(
            CapabilityRegistry::build(vec![first, second]),
            Err(RegistryError::DuplicateName(_))
        ),
        "duplicate capability names must fail host construction"
    );
}

/// D2: a def registered without a backend is rejected at build time — there is no fallback
/// egress to serve it, so the failure surfaces at construction, never at request time.
#[test]
fn missing_backend_is_rejected() {
    let def = CapabilityDef::new("db", "", "", Trust::OperatorSupplied);
    assert!(
        matches!(
            CapabilityRegistry::build(vec![def]),
            Err(RegistryError::MissingBackend(_))
        ),
        "a backend-less capability must fail host construction"
    );
}

/// A host with registered capabilities but none enabled for the invocation exposes no
/// `$std.io` at all (the stock server's shape: it enables nothing).
#[test]
fn no_enabled_capability_means_no_io() {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let reg = one("orders", Arc::new(EchoEgress));
    let script = "function handler() { return json(typeof $std.io); }";
    let json = run_ok(&params(
        &runtime,
        script,
        Profile::Full,
        Reg::new(&reg, &[]),
    ));
    assert!(json.contains("undefined"), "no enabled def ⇒ no io: {json}");
}

/// D4/1.5: a `ScriptControlled` def targeting a private IP is rejected *before* the backend
/// is reached — the SSRF guard runs pre-connect, inside the mux.
#[test]
fn script_controlled_private_ip_rejected_pre_connect() {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let called = Arc::new(AtomicBool::new(false));
    let backend: Arc<dyn Egress> = Arc::new(RecordingEgress {
        called: Arc::clone(&called),
        reply: "{\"ok\":true}".to_owned(),
    });
    let def = CapabilityDef::new("db", "", "", Trust::ScriptControlled(host_policy()))
        .with_backend(backend);
    let reg = CapabilityRegistry::build(vec![def]).unwrap_or_else(|_err| unreachable!());
    let script =
        "function handler() { return json($std.io.call('db', 'get', { host: '10.0.0.1' })); }";
    let exec = run(&params(
        &runtime,
        script,
        Profile::Full,
        Reg::new(&reg, &["db"]),
    ))
    .unwrap_or_else(|_err| unreachable!());
    assert!(
        matches!(exec.outcome, ExecOutcome::Error(_)),
        "a private-IP target must be rejected"
    );
    assert!(
        !called.load(Ordering::Relaxed),
        "the backend must never be reached (pre-connect block)"
    );
}

/// A `ScriptControlled` def targeting a public host is permitted through to the backend.
#[test]
fn script_controlled_public_host_reaches_backend() {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let called = Arc::new(AtomicBool::new(false));
    let backend: Arc<dyn Egress> = Arc::new(RecordingEgress {
        called: Arc::clone(&called),
        reply: "{\"ok\":true}".to_owned(),
    });
    let def = CapabilityDef::new("db", "", "", Trust::ScriptControlled(host_policy()))
        .with_backend(backend);
    let reg = CapabilityRegistry::build(vec![def]).unwrap_or_else(|_err| unreachable!());
    let script =
        "function handler() { return json($std.io.call('db', 'get', { host: '93.184.216.34' })); }";
    let json = run_ok(&params(
        &runtime,
        script,
        Profile::Full,
        Reg::new(&reg, &["db"]),
    ));
    assert!(
        json.contains("\"ok\":true"),
        "public host reaches the backend: {json}"
    );
    assert!(called.load(Ordering::Relaxed), "the backend was reached");
}

/// D9/1.6: when the trust-policy hook itself errors, the mux denies the call rather than
/// falling through to the I/O.
#[test]
fn mux_fails_closed_on_policy_error() {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let called = Arc::new(AtomicBool::new(false));
    let backend: Arc<dyn Egress> = Arc::new(RecordingEgress {
        called: Arc::clone(&called),
        reply: "{}".to_owned(),
    });
    // A policy whose extractor always fails — the enforcement cannot be evaluated.
    let extractor: Arc<TargetExtractor> =
        Arc::new(|_payload: &str| Err("policy hook exploded".to_owned()));
    let policy = SsrfPolicy::new(Arc::from(Vec::<String>::new()), extractor);
    let def =
        CapabilityDef::new("db", "", "", Trust::ScriptControlled(policy)).with_backend(backend);
    let reg = CapabilityRegistry::build(vec![def]).unwrap_or_else(|_err| unreachable!());
    let script = "function handler() { return json($std.io.call('db', 'get', {})); }";
    let exec = run(&params(
        &runtime,
        script,
        Profile::Full,
        Reg::new(&reg, &["db"]),
    ))
    .unwrap_or_else(|_err| unreachable!());
    assert!(
        matches!(exec.outcome, ExecOutcome::Error(_)),
        "a failing policy hook must deny the call"
    );
    assert!(
        !called.load(Ordering::Relaxed),
        "the backend must never be reached when enforcement fails"
    );
}

/// D9: a *panicking* enforcement hook also denies (fail-closed), never reaching the backend.
#[test]
fn mux_fails_closed_on_policy_panic() {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let called = Arc::new(AtomicBool::new(false));
    let backend: Arc<dyn Egress> = Arc::new(RecordingEgress {
        called: Arc::clone(&called),
        reply: "{}".to_owned(),
    });
    let extractor: Arc<TargetExtractor> =
        Arc::new(|_payload: &str| unreachable!("policy hook panics"));
    let policy = SsrfPolicy::new(Arc::from(Vec::<String>::new()), extractor);
    let def =
        CapabilityDef::new("db", "", "", Trust::ScriptControlled(policy)).with_backend(backend);
    let reg = CapabilityRegistry::build(vec![def]).unwrap_or_else(|_err| unreachable!());
    let script = "function handler() { return json($std.io.call('db', 'get', {})); }";
    let exec = run(&params(
        &runtime,
        script,
        Profile::Full,
        Reg::new(&reg, &["db"]),
    ))
    .unwrap_or_else(|_err| unreachable!());
    assert!(
        matches!(exec.outcome, ExecOutcome::Error(_)),
        "a panicking policy hook must deny the call"
    );
    assert!(
        !called.load(Ordering::Relaxed),
        "the backend must never be reached on a panic"
    );
}

/// D2: each name reaches only the backend registered under it — two capabilities, two
/// backends, one execution.
#[test]
fn each_name_reaches_its_own_backend() {
    let runtime = Runtime::new().unwrap_or_else(|_err| unreachable!());
    let local_called = Arc::new(AtomicBool::new(false));
    let local: Arc<dyn Egress> = Arc::new(RecordingEgress {
        called: Arc::clone(&local_called),
        reply: "{\"served\":\"orders\"}".to_owned(),
    });
    let orders = CapabilityDef::new("orders", "", "", Trust::OperatorSupplied).with_backend(local);
    let queue = CapabilityDef::new("queue", "", "", Trust::OperatorSupplied)
        .with_backend(Arc::new(EchoEgress));
    let reg = CapabilityRegistry::build(vec![orders, queue]).unwrap_or_else(|_err| unreachable!());
    let script = "function handler() { return json({ \
            a: $std.io.call('orders', 'ping', {}), \
            b: $std.io.call('queue', 'publish', { m: 1 }) }); }";
    let json = run_ok(&params(
        &runtime,
        script,
        Profile::Full,
        Reg::new(&reg, &["orders", "queue"]),
    ));
    assert!(
        json.contains("\"served\":\"orders\""),
        "orders served by its backend: {json}"
    );
    assert!(
        json.contains("echoed"),
        "queue served by its backend: {json}"
    );
    assert!(
        local_called.load(Ordering::Relaxed),
        "the orders backend was used"
    );
}
