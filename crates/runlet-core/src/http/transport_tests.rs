//! The `HttpTransport` seam: a stub transport serves the `$std.http` call in-band, and the
//! core URL guard (`allowed_hosts`) rejects a request before it ever reaches the transport.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rquickjs::{Context, Runtime};

use super::{HttpError, HttpRequest, HttpResponse, HttpTransport, inject_http};

/// Answers every request with a fixed `201 {"ok":true}`.
struct Stub;

impl HttpTransport for Stub {
    fn send(&self, _req: &HttpRequest<'_>) -> Result<HttpResponse, HttpError> {
        Ok(HttpResponse {
            status: 201,
            body: "{\"ok\":true}".into(),
        })
    }
}

/// Records whether it was ever called.
struct Flag(Arc<AtomicBool>);

impl HttpTransport for Flag {
    fn send(&self, _req: &HttpRequest<'_>) -> Result<HttpResponse, HttpError> {
        self.0.store(true, Ordering::SeqCst);
        Ok(HttpResponse {
            status: 200,
            body: String::new(),
        })
    }
}

/// Injects `$std.http` over `transport` (allowing only `api.example.com`) and evaluates `expr`.
fn eval_with(transport: Arc<dyn HttpTransport>, expr: &str) -> String {
    let rt = Runtime::new().expect("runtime");
    let ctx = Context::full(&rt).expect("context");
    ctx.with(|qctx| {
        qctx.eval::<(), _>("globalThis.$std = {};").expect("std");
        let _metrics = inject_http(
            &qctx,
            &["api.example.com".into()],
            10,
            false,
            false,
            transport,
        )
        .expect("inject");
        qctx.eval::<String, _>(expr).expect("eval")
    })
}

#[test]
fn stub_transport_serves_in_band_response() {
    let out = eval_with(
        Arc::new(Stub),
        r#"JSON.stringify($std.http.get("https://api.example.com/x"))"#,
    );
    assert_eq!(out, r#"{"status":201,"data":{"ok":true}}"#);
}

#[test]
fn unlisted_host_never_reaches_transport() {
    let hit = Arc::new(AtomicBool::new(false));
    let out = eval_with(
        Arc::new(Flag(Arc::clone(&hit))),
        r#"JSON.stringify($std.http.get("https://other.example/x"))"#,
    );
    assert!(!hit.load(Ordering::SeqCst), "transport must not be called");
    let res: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(res["status"], 0);
    assert_eq!(res["error"]["code"], "HTTP_SSRF_BLOCKED");
}
