//! Fixture-backed [`HttpTransport`] for `runlet test`: serves `$std.http` from the canned
//! exchanges in a test case, records every request, and never touches the network.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use runlet_core::errors::{ErrorOwner, Fault};
use runlet_core::{HttpError, HttpRequest, HttpResponse, HttpTransport};
use serde_json::Value;

use super::file::Fixture;

/// Fault returned in-band when a request matches no fixture.
pub(crate) const HTTP_NO_FIXTURE: Fault =
    Fault::new("HTTP_NO_FIXTURE", false, ErrorOwner::Developer);

/// Fault returned if the internal lock was poisoned by a panicking thread.
const HTTP_FIXTURE_STATE: Fault = Fault::new("HTTP_FIXTURE_STATE", false, ErrorOwner::Developer);

/// One request the script made.
///
/// `body` is the parsed JSON body; a non-empty body that is not valid JSON is recorded as
/// `Value::String(raw)`, and an empty body as `None`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecordedRequest {
    /// HTTP method as sent.
    pub(crate) method: String,
    /// Full URL.
    pub(crate) url: String,
    /// Parsed body, if any.
    pub(crate) body: Option<Value>,
    /// Request headers.
    pub(crate) headers: BTreeMap<String, String>,
}

/// What happened over a case's run.
#[derive(Debug)]
pub(crate) struct FixtureReport {
    /// Every request, in order (matched or not).
    pub(crate) requests: Vec<RecordedRequest>,
    /// The requests that matched no fixture.
    pub(crate) unmatched: Vec<RecordedRequest>,
    /// Fixtures that did not answer exactly `times` requests.
    pub(crate) unused: Vec<UnusedFixture>,
}

/// A fixture that answered fewer requests than its `times`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnusedFixture {
    /// Position in the case's `http` list.
    pub(crate) index: usize,
    /// Fixture request method.
    pub(crate) method: String,
    /// Fixture request URL.
    pub(crate) url: String,
    /// Requests it answered.
    pub(crate) answered: u32,
    /// Requests it had to answer.
    pub(crate) times: u32,
}

/// Mutable transport state.
struct State {
    /// The case's fixtures.
    fixtures: Vec<Fixture>,
    /// Uses left per fixture, parallel to `fixtures`.
    remaining: Vec<u32>,
    /// Times each fixture matched, parallel to `fixtures`.
    hits: Vec<u32>,
    /// Every request, in order.
    requests: Vec<RecordedRequest>,
    /// Requests that matched no fixture.
    unmatched: Vec<RecordedRequest>,
}

/// Serves requests from fixtures; fails explicitly when none matches.
pub(crate) struct FixtureTransport {
    /// Fixtures and recorded traffic.
    state: Mutex<State>,
}

impl FixtureTransport {
    /// Builds a transport over a case's fixtures.
    pub(crate) fn new(fixtures: Vec<Fixture>) -> Self {
        let remaining = fixtures.iter().map(|fixture| fixture.times).collect();
        let hits = fixtures.iter().map(|_| 0).collect();
        Self {
            state: Mutex::new(State {
                fixtures,
                remaining,
                hits,
                requests: Vec::new(),
                unmatched: Vec::new(),
            }),
        }
    }

    /// Snapshot of what was requested and which fixtures were not fully used.
    pub(crate) fn finish(&self) -> FixtureReport {
        let state = self.lock_recovering();
        FixtureReport {
            requests: state.requests.clone(),
            unmatched: state.unmatched.clone(),
            unused: state
                .fixtures
                .iter()
                .zip(&state.remaining)
                .zip(&state.hits)
                .enumerate()
                .filter(|&(_, ((_, &left), _))| left > 0)
                .map(|(index, ((fixture, _), &answered))| UnusedFixture {
                    index,
                    method: fixture.request.method.clone(),
                    url: fixture.request.url.clone(),
                    answered,
                    times: fixture.times,
                })
                .collect(),
        }
    }

    /// Locks, recovering the data if a panic poisoned the mutex.
    fn lock_recovering(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Parses a request body: empty ⇒ `None`, JSON ⇒ the value, otherwise the raw string.
fn parse_body(raw: &str) -> Option<Value> {
    if raw.is_empty() {
        return None;
    }
    Some(serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_owned())))
}

/// Whether `fixture` matches the recorded request (method/headers case-insensitive, URL exact).
fn matches(fixture: &Fixture, recorded: &RecordedRequest, raw_body_is_json: bool) -> bool {
    let want = &fixture.request;
    if !want.method.eq_ignore_ascii_case(&recorded.method) || want.url != recorded.url {
        return false;
    }
    match &want.body {
        // `"body": null`: the request must have had no body at all.
        Some(Value::Null) if recorded.body.is_some() => return false,
        Some(Value::Null) | None => {}
        Some(body) => {
            if !raw_body_is_json || recorded.body.as_ref() != Some(body) {
                return false;
            }
        }
    }
    want.headers.as_ref().is_none_or(|headers| {
        headers.iter().all(|(name, value)| {
            recorded
                .headers
                .iter()
                .any(|(have, got)| have.eq_ignore_ascii_case(name) && got == value)
        })
    })
}

/// Renders a fixture response body as the text `$std.http` receives.
fn render_body(body: &Value) -> String {
    match body {
        Value::String(text) => text.clone(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => {
            body.to_string()
        }
    }
}

/// Records `recorded` and serves the first fixture with uses left that matches it.
fn serve(
    state: &mut State,
    recorded: RecordedRequest,
    body_is_json: bool,
) -> Result<HttpResponse, HttpError> {
    let found = state
        .fixtures
        .iter()
        .zip(state.remaining.iter())
        .position(|(fixture, &left)| left > 0 && matches(fixture, &recorded, body_is_json));
    let message = format!("no fixture matches {} {}", recorded.method, recorded.url);
    state.requests.push(recorded.clone());
    let Some(index) = found else {
        state.unmatched.push(recorded);
        return Err(HttpError::new(HTTP_NO_FIXTURE, message));
    };
    if let Some(left) = state.remaining.get_mut(index) {
        *left = left.saturating_sub(1);
    }
    if let Some(hit) = state.hits.get_mut(index) {
        *hit = hit.saturating_add(1);
    }
    state
        .fixtures
        .get(index)
        .map(|fixture| HttpResponse {
            status: fixture.response.status,
            body: render_body(&fixture.response.body),
        })
        .ok_or_else(|| HttpError::new(HTTP_NO_FIXTURE, message))
}

impl HttpTransport for FixtureTransport {
    fn send(&self, req: &HttpRequest<'_>) -> Result<HttpResponse, HttpError> {
        let recorded = RecordedRequest {
            method: req.method.to_owned(),
            url: req.url.to_owned(),
            body: parse_body(req.body),
            headers: req.headers.clone(),
        };
        let body_is_json = !req.body.is_empty() && serde_json::from_str::<Value>(req.body).is_ok();
        serve(
            &mut *self.state.lock().map_err(|_| {
                HttpError::new(
                    HTTP_FIXTURE_STATE,
                    "fixture transport state is poisoned".to_owned(),
                )
            })?,
            recorded,
            body_is_json,
        )
    }

    fn is_deterministic(&self) -> bool {
        true
    }
}
