//! The always-on runtime standard library for the sandbox, under `$std`.
//!
//! Pure, zero-I/O helpers grouped at `$std.crypto` (hashing, HMAC, UUID, encoding), plus the
//! operator surfaces `$std.env` / `$std.secrets`. Pure like `$`/`$std.decimal` — crypto is always
//! injected, no config, no per-op metering.
//!
//! Date/time is **not** here: it lives in the first-class top-level `$std.datetime`
//! value-util (`js/datetime.js`), whose calendar/timezone math is served by the
//! `datetime` domain in this same `__sys` bridge (see the `-- datetime` section
//! below). The crypto surface is grouped under `$std.crypto`.
//!
//! FFI: every op crosses the boundary as `__sys(domain, op, payload_json)` and
//! returns `{"v": <result>}` on success or `{"error": <message>}` on failure
//! (mirroring `decimal.rs`). Errors throw a plain JS `Error` in the wrapper, so
//! they classify as developer/script errors — no `__runlet` capability tag is
//! needed (these helpers do no I/O).
//!
//! ## Secrets are use-not-extract — the hard multi-tenant guarantee
//!
//! Tenants run arbitrary JS, so a secret must be **usable** without being
//! **extractable**. The guarantee is structural, not heuristic:
//!
//! 1. **Plaintext never enters the JS heap.** Secret values stay in this Rust
//!    module's per-request [`SecretStore`]; the JS side receives only **opaque
//!    handles** carrying the secret's *name* (see `js/sys.js`). There is no JS
//!    value a script can coerce, slice, or stringify back into the plaintext —
//!    every coercion (`String`, template, `JSON.stringify`, `valueOf`) yields
//!    `"[secret:NAME]"`.
//! 2. **The only op that resolves a handle is HMAC, in the key position.** A
//!    handle reaches plaintext solely via `crypto.hmac({key_ref})`, whose output
//!    is a one-way digest. No native op returns, encodes, or echoes plaintext;
//!    encode/hash/url ops reject handles outright (in JS).
//!
//! That makes extraction impossible *by construction*: there is no decode path to
//! filter, because the plaintext is never present in any JS value to begin with. (We
//! deliberately keep **no** output-redaction fallback — a scan only catches
//! un-transformed values, so it would be evadable security theater, not a guarantee.)
//!
//! *Honest caveat:* HMAC of a **low-entropy** secret is offline-brute-forceable
//! by anyone who can call `hmac` — inherent to HMAC, not a leak here. Secrets
//! must be high-entropy.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use jiff::civil::{Date, DateTime, Time};
use jiff::fmt::temporal::{Pieces, PiecesOffset, TimeZoneAnnotationKind};
use jiff::tz::{self, AmbiguousOffset, Offset, TimeZone};
use jiff::{SignedDuration, Span, Timestamp};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use regex::{Captures, Regex};
use rquickjs::{Ctx, Function, Object, Value as JsValue};
use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256, Sha512};
use uuid::Uuid;

use crate::sandbox;

/// Per-request runtime-stdlib context: operator-supplied env + secrets (both opt-in).
///
/// `env` values are returnable plain config; `secrets` plaintext never reaches JS —
/// it stays Rust-side in the [`SecretStore`] and surfaces only as opaque handles.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SysConfig {
    /// Plain config values, exposed (and returnable) at `$std.env`.
    #[serde(default)]
    pub env: Map<String, Value>,
    /// Secret values: plaintext kept Rust-side; `$std.secrets` exposes opaque handles.
    #[serde(default)]
    pub secrets: Map<String, Value>,
}

impl SysConfig {
    /// Per-request name→plaintext map, kept Rust-side and resolved only by HMAC.
    /// Non-string secrets are skipped — a credential is always a string.
    fn secret_store(&self) -> SecretStore {
        self.secrets
            .iter()
            .filter_map(|(name, val)| val.as_str().map(|plain| (name.clone(), plain.to_owned())))
            .collect()
    }

    /// The configured secret names (string-valued only) — the only thing the JS
    /// side learns; it builds an opaque handle per name (no plaintext crosses).
    fn secret_names(&self) -> Vec<&str> {
        self.secrets
            .iter()
            .filter(|(_name, val)| val.is_string())
            .map(|(name, _val)| name.as_str())
            .collect()
    }
}

/// Per-request secret plaintext, indexed by name. Lives only in Rust (captured by
/// the `__sys` native closure); the JS side never sees a value, only opaque handles.
type SecretStore = HashMap<String, String>;

/// JS wrapper — loaded from `src/js/sys.js` at compile time.
pub(crate) const SYS_WRAPPER: &str = include_str!("js/sys.js");

/// Milliseconds in one second.
const MILLIS_PER_SECOND: i64 = 1000;
/// Seconds in one minute.
const SECONDS_PER_MINUTE: u64 = 60;
/// Seconds in one hour.
const SECONDS_PER_HOUR: u64 = 3600;
/// Seconds in one day.
const SECONDS_PER_DAY: u64 = 86_400;

/// Registers the eager `__sys` FFI bridge (the cheap native half), capturing the secret plaintext
/// store. The `$std.crypto`/`env`/`secrets` wrapper is built lazily by the engine on first access;
/// this only installs the bridge those members ride (D2). The secret plaintext lives in the closure
/// here and is resolved only by HMAC — it never crosses into JS (see module docs).
///
/// # Errors
///
/// Returns an error if registration fails.
pub(crate) fn register_native(
    qctx: &Ctx<'_>,
    sys_config: Option<&SysConfig>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let secrets = sys_config.map(SysConfig::secret_store).unwrap_or_default();

    let sys_fn = Function::new(
        qctx.clone(),
        move |domain: String, op: String, payload: String| -> String {
            match dispatch(&domain, &op, &payload, &secrets) {
                Ok(value) => value_json(&value),
                Err(err) => sandbox::error_json(&err),
            }
        },
    )?
    .with_name("__sys")?;

    qctx.globals().set("__sys", sys_fn)?;
    Ok(())
}

/// Builds the JS post-step that populates `$std.env`/`$std.secrets` from `cfg`, to run **inside**
/// the lazy sys build (after `SYS_WRAPPER` defines `__sysMakeSecrets`, with `$std` bound to the
/// build scratch). `env` is embedded as its JSON literal (trusted operator config); `secrets` is
/// built from names only via the wrapper's handle factory (no plaintext crosses into JS). Returns
/// the empty string when there is no config (the wrapper's `{}` defaults then stand).
///
/// # Errors
///
/// Returns an error if serializing the env map / secret names fails.
pub(crate) fn context_post_step(cfg: &SysConfig) -> Result<String, Box<dyn Error + Send + Sync>> {
    let env_json = serde_json::to_string(&cfg.env)?;
    let names_json = serde_json::to_string(&cfg.secret_names())?;
    Ok(format!(
        "$std.env = {env_json}; $std.secrets = globalThis.__sysMakeSecrets({names_json});"
    ))
}

/// Injects the runtime stdlib under `$std` eagerly (native bridge + wrapper + context).
///
/// Retained for the module's own unit tests; the engine registers the native eagerly and builds the
/// wrapper lazily instead. Populates `$std.crypto` (always on, pure), plus `$std.env`/`$std.secrets`
/// only when `sys_config` is present (opt-in).
///
/// # Errors
///
/// Returns an error if registration or JS eval fails.
pub fn inject_sys(
    qctx: &Ctx<'_>,
    sys_config: Option<&SysConfig>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    register_native(qctx, sys_config)?;

    let wrapper: JsValue<'_> = qctx.eval(SYS_WRAPPER)?;
    drop(wrapper);

    if let Some(cfg) = sys_config {
        inject_context(qctx, cfg)?;
    }
    Ok(())
}

/// Populates `$std.env` (plain, returnable values) and `$std.secrets` (opaque
/// handles) from operator config. Crucially, **no secret plaintext is set on any
/// JS value** — only the secret *names* are sent, and the JS wrapper turns each
/// into a frozen handle whose plaintext is reachable solely via Rust-side HMAC.
fn inject_context(qctx: &Ctx<'_>, cfg: &SysConfig) -> Result<(), Box<dyn Error + Send + Sync>> {
    let std_obj: Object<'_> = qctx.globals().get("$std")?;
    let env_val: JsValue<'_> = qctx.json_parse(serde_json::to_string(&cfg.env)?)?;
    std_obj.set("env", env_val)?;

    // Build the handle map from names only — `__sysMakeSecrets` is defined by the
    // wrapper and returns a frozen object of opaque handles (no plaintext).
    let names_json = serde_json::to_string(&cfg.secret_names())?;
    let snippet = format!("$std.secrets = globalThis.__sysMakeSecrets({names_json});");
    let built: JsValue<'_> = qctx.eval(snippet)?;
    drop(built);
    Ok(())
}

// -- Dispatch ---------------------------------------------------------------

/// Routes a `__sys` call to the right domain handler.
fn dispatch(domain: &str, op: &str, payload: &str, secrets: &SecretStore) -> Result<Value, String> {
    let parsed: Value =
        serde_json::from_str(payload).map_err(|err| format!("invalid payload: {err}"))?;
    match domain {
        "crypto" => crypto_dispatch(op, &parsed, secrets),
        "datetime" => datetime_dispatch(op, &parsed),
        other => Err(format!("unknown sys domain: '{other}'")),
    }
}

/// Wraps a result value in the `{"v": ...}` success envelope.
fn value_json(value: &Value) -> String {
    match serde_json::to_string(value) {
        Ok(inner) => format!("{{\"v\":{inner}}}"),
        Err(_err) => "{\"error\":\"failed to encode result\"}".to_owned(),
    }
}

// -- Payload helpers --------------------------------------------------------

/// Reads a required string field from the payload object.
fn field_str<'a>(payload: &'a Value, key: &str) -> Result<&'a str, String> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing string field '{key}'"))
}

/// Reads a required integer field from the payload object.
fn field_i64(payload: &Value, key: &str) -> Result<i64, String> {
    payload
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("missing integer field '{key}'"))
}

// -- crypto -----------------------------------------------------------------

/// Routes a `$std.crypto` op.
fn crypto_dispatch(op: &str, payload: &Value, secrets: &SecretStore) -> Result<Value, String> {
    match op {
        "sha256" => Ok(Value::String(sha256_hex(field_str(payload, "data")?))),
        "sha512" => Ok(Value::String(sha512_hex(field_str(payload, "data")?))),
        "hmac" => hmac_op(payload, secrets),
        "uuid" => Ok(Value::String(Uuid::now_v7().to_string())),
        "base64_encode" | "base64_decode" | "base64url_encode" | "base64url_decode"
        | "hex_encode" | "hex_decode" | "url_encode" | "url_decode" => {
            encoding_dispatch(op, payload)
        }
        other => Err(format!("unknown crypto op: '{other}'")),
    }
}

/// SHA-256 of a UTF-8 string, hex-encoded.
fn sha256_hex(data: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data.as_bytes());
    hex::encode(hasher.finalize())
}

/// SHA-512 of a UTF-8 string, hex-encoded.
fn sha512_hex(data: &str) -> String {
    let mut hasher = Sha512::new();
    hasher.update(data.as_bytes());
    hex::encode(hasher.finalize())
}

/// HMAC over `{algo, key|key_ref, msg, encoding}` → encoded digest.
///
/// The key is either a script-supplied `key` string or a `key_ref` naming an
/// operator secret resolved from [`SecretStore`] — the *only* path by which secret
/// plaintext is read, and a one-way one (the output is a digest, never the key).
fn hmac_op(payload: &Value, secrets: &SecretStore) -> Result<Value, String> {
    let algo = field_str(payload, "algo")?;
    let key = resolve_key(payload, secrets)?;
    let msg = field_str(payload, "msg")?;
    let encoding = payload
        .get("encoding")
        .and_then(Value::as_str)
        .unwrap_or("hex");
    let bytes = match algo {
        "sha256" => hmac_sha256(key.as_bytes(), msg.as_bytes())?,
        "sha512" => hmac_sha512(key.as_bytes(), msg.as_bytes())?,
        other => return Err(format!("unsupported hmac algorithm: '{other}'")),
    };
    Ok(Value::String(encode_bytes(&bytes, encoding)?))
}

/// Resolves the HMAC key: a `key_ref` looks up secret plaintext (Rust-only), else a
/// plain `key` string is used. The resolved plaintext is returned to the caller for
/// immediate one-way hashing and never serialized back across the FFI boundary.
fn resolve_key(payload: &Value, secrets: &SecretStore) -> Result<String, String> {
    if let Some(name) = payload.get("key_ref").and_then(Value::as_str) {
        return secrets
            .get(name)
            .cloned()
            .ok_or_else(|| format!("unknown secret: '{name}'"));
    }
    Ok(field_str(payload, "key")?.to_owned())
}

/// HMAC-SHA-256 raw bytes.
fn hmac_sha256(key: &[u8], msg: &[u8]) -> Result<Vec<u8>, String> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key).map_err(|err| format!("hmac key error: {err}"))?;
    mac.update(msg);
    Ok(mac.finalize().into_bytes().to_vec())
}

/// HMAC-SHA-512 raw bytes.
fn hmac_sha512(key: &[u8], msg: &[u8]) -> Result<Vec<u8>, String> {
    let mut mac =
        Hmac::<Sha512>::new_from_slice(key).map_err(|err| format!("hmac key error: {err}"))?;
    mac.update(msg);
    Ok(mac.finalize().into_bytes().to_vec())
}

/// Encodes raw bytes as `hex` / `base64` / `base64url`.
fn encode_bytes(bytes: &[u8], encoding: &str) -> Result<String, String> {
    match encoding {
        "hex" => Ok(hex::encode(bytes)),
        "base64" => Ok(STANDARD.encode(bytes)),
        "base64url" => Ok(URL_SAFE_NO_PAD.encode(bytes)),
        other => Err(format!("unsupported encoding: '{other}'")),
    }
}

/// Routes the encode/decode ops (`base64`/`base64url`/`hex`/`url`).
fn encoding_dispatch(op: &str, payload: &Value) -> Result<Value, String> {
    let data = field_str(payload, "data")?;
    match op {
        "base64_encode" => Ok(Value::String(STANDARD.encode(data.as_bytes()))),
        "base64_decode" => decode_utf8(&base64_decode(&STANDARD, data)?),
        "base64url_encode" => Ok(Value::String(URL_SAFE_NO_PAD.encode(data.as_bytes()))),
        "base64url_decode" => decode_utf8(&base64_decode(&URL_SAFE_NO_PAD, data)?),
        "hex_encode" => Ok(Value::String(hex::encode(data.as_bytes()))),
        "hex_decode" => {
            decode_utf8(&hex::decode(data).map_err(|err| format!("invalid hex: {err}"))?)
        }
        "url_encode" => Ok(Value::String(
            utf8_percent_encode(data, NON_ALPHANUMERIC).to_string(),
        )),
        "url_decode" => url_decode(data),
        other => Err(format!("unknown encoding op: '{other}'")),
    }
}

/// Decodes a base64 string with the given engine.
fn base64_decode<E: Engine>(engine: &E, data: &str) -> Result<Vec<u8>, String> {
    engine
        .decode(data)
        .map_err(|err| format!("invalid base64: {err}"))
}

/// Turns decoded bytes back into a UTF-8 string, erroring on non-text input.
fn decode_utf8(bytes: &[u8]) -> Result<Value, String> {
    String::from_utf8(bytes.to_vec())
        .map(Value::String)
        .map_err(|err| format!("decoded bytes are not valid utf-8: {err}"))
}

/// Percent-decodes a string back to UTF-8.
fn url_decode(data: &str) -> Result<Value, String> {
    percent_decode_str(data)
        .decode_utf8()
        .map(|decoded| Value::String(decoded.into_owned()))
        .map_err(|err| format!("invalid percent-encoding: {err}"))
}

// -- datetime ---------------------------------------------------------------
//
// Serves the top-level `datetime` value-util (`js/datetime.js`). The JS side holds the immutable
// value (a UTC epoch-millis instant + an optional IANA zone for a *view*); this domain does the
// jiff calendar/timezone math. Ops take `ms` (the canonical instant) and, where the answer is
// zone-dependent (components, boundaries, formatting), an optional IANA `zone` (UTC when absent).
// The canonical instant is never changed by a zone — only the interpretation is.
//
// Standards profile (see docs/10-datetime.md): input is RFC 3339, its RFC 9557 `[zone]` extension,
// or ISO 8601 complete calendar dates/date-times in basic or extended format; output is always
// RFC 3339 (+ RFC 9557 suffix for a zoned view), so every output parses back to the same value.
//
// Range: exactly RFC 3339's — years 0000..=9999 — in UTC and in every zoned view, **including**
// `9999-12-31T23:59:59.999Z`, the ubiquitous "no end date" sentinel in enterprise data. jiff's
// `Timestamp` stops ~2h short of that (it reserves room for any offset), so instants are handled as
// UTC `civil::DateTime`s offset from the Unix epoch, and `Timestamp` is only used to look up a
// zone's offset (see `offset_at`). Precision is milliseconds; finer fractions truncate.

/// The Unix epoch as a UTC civil datetime — the origin for epoch-millis ↔ civil conversion.
const EPOCH: DateTime = DateTime::constant(1970, 1, 1, 0, 0, 0, 0);

/// The first representable civil datetime (RFC 3339's lower bound).
const MIN_CIVIL: DateTime = DateTime::constant(0, 1, 1, 0, 0, 0, 0);

/// The last representable civil datetime (RFC 3339's upper bound, at millisecond precision).
const MAX_CIVIL: DateTime = DateTime::constant(9999, 12, 31, 23, 59, 59, 999_000_000);

/// Nanoseconds in one millisecond.
const NANOS_PER_MILLI: i32 = 1_000_000;

/// Digits of fractional second jiff accepts (nanoseconds); longer RFC 3339 fractions truncate.
const MAX_FRACTION_DIGITS: usize = 9;

/// Error for an instant outside the supported range.
const OUT_OF_RANGE: &str = "timestamp out of range (supported: years 0000-9999)";

/// Error for a date/time part that does not fit (or is invalid for) the calendar.
const PARTS_OUT_OF_RANGE: &str = "date parts are out of range";

/// Routes a `datetime` op.
fn datetime_dispatch(op: &str, payload: &Value) -> Result<Value, String> {
    match op {
        "now" => Ok(Value::from(now_millis()?)),
        "parse" => datetime_parse(payload),
        "from" => datetime_from(payload),
        "add" => datetime_add(payload),
        "parts" => datetime_parts(payload),
        "start_of" => datetime_boundary(payload, false),
        "end_of" => datetime_boundary(payload, true),
        "iso" => datetime_iso(payload),
        "format" => datetime_format(payload),
        "diff" => datetime_diff(payload),
        other => Err(format!("unknown datetime op: '{other}'")),
    }
}

/// Current wall-clock instant as epoch milliseconds. The **only** ambient-clock reader in this
/// domain — removed (not stubbed) under `Profile::Deterministic`: the lazy `datetime` builder
/// constructs the variant with `datetime.now` deleted (see `engine::build_unit_sources`).
fn now_millis() -> Result<i64, String> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("system clock error: {err}"))?;
    i64::try_from(elapsed.as_millis()).map_err(|err| format!("timestamp overflow: {err}"))
}

/// Parses the `input` field (ISO string, date-only, or epoch millis) → `{ms, zone}`, where `zone` is
/// the IANA name from an RFC 9557 suffix (the value then carries that zoned view) or `null`.
fn datetime_parse(payload: &Value) -> Result<Value, String> {
    let input = payload
        .get("input")
        .ok_or_else(|| "missing 'input'".to_owned())?;
    let (ms, zone) = parse_input(input)?;
    Ok(serde_json::json!({ "ms": ms, "zone": zone }))
}

/// Resolves a JSON value (string or number) to epoch milliseconds plus an optional view zone.
fn parse_input(input: &Value) -> Result<(i64, Option<String>), String> {
    match input {
        Value::Number(num) => {
            let ms = num
                .as_i64()
                .ok_or_else(|| "epoch millis must be an integer".to_owned())?;
            utc_civil(ms).map(|_dt| (ms, None))
        }
        Value::String(text) => parse_date_str(text),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => {
            Err("datetime input must be an ISO string or epoch millis".to_owned())
        }
    }
}

/// The accepted string profile, as anchored patterns over ASCII digits:
/// - date — ISO 8601 complete calendar date, extended (`2026-07-10`) or basic (`20260710`); read
///   as midnight UTC;
/// - extended date-time — RFC 3339 `date-time` (separator `T`/`t`/space, `Z`/`z`/`±HH:MM`), plus
///   ISO 8601's `,` decimal sign and `±HH` offset, plus RFC 9557 `[...]` suffixes;
/// - basic date-time — ISO 8601 basic format throughout (`20260710T133000Z`, `±HHMM`/`±HH`).
///
/// Mixed basic/extended strings (forbidden by ISO 8601), reduced precision (`2026-07`, `13:30`),
/// expanded years, week/ordinal dates and offset-less date-times all fail to match. These patterns
/// only gate and capture text: jiff parses and validates every value (see `parse_canonical`).
const DATE_PATTERN: &str = concat!(
    "^(?P<y>[0-9]{4})",
    "(?:-(?P<mo>[0-9]{2})-(?P<d>[0-9]{2})|(?P<bmo>[0-9]{2})(?P<bd>[0-9]{2}))$",
);

/// Extended-format date-time; see [`DATE_PATTERN`].
const EXTENDED_PATTERN: &str = concat!(
    "^(?P<y>[0-9]{4})-(?P<mo>[0-9]{2})-(?P<d>[0-9]{2})",
    "[Tt ](?P<h>[0-9]{2}):(?P<mi>[0-9]{2}):(?P<s>[0-9]{2})(?:[.,](?P<f>[0-9]+))?",
    "(?:(?P<z>[Zz])|(?P<sign>[+-])(?P<oh>[0-9]{2})(?::(?P<om>[0-9]{2}))?)",
    r"(?P<sfx>(?:\[[^\[\]]+\])*)$",
);

/// Basic-format date-time; see [`DATE_PATTERN`].
const BASIC_PATTERN: &str = concat!(
    "^(?P<y>[0-9]{4})(?P<mo>[0-9]{2})(?P<d>[0-9]{2})",
    "[Tt](?P<h>[0-9]{2})(?P<mi>[0-9]{2})(?P<s>[0-9]{2})(?:[.,](?P<f>[0-9]+))?",
    "(?:(?P<z>[Zz])|(?P<sign>[+-])(?P<oh>[0-9]{2})(?P<om>[0-9]{2})?)$",
);

/// The compiled profile patterns (date, extended, basic), or `None` if any failed to compile —
/// then every string is rejected (fail closed; `datetime_profile_tests::patterns_compile` guards).
fn profile_patterns() -> Option<&'static [Regex; 3]> {
    static PATTERNS: OnceLock<Option<[Regex; 3]>> = OnceLock::new();
    PATTERNS
        .get_or_init(|| {
            Some([
                Regex::new(DATE_PATTERN).ok()?,
                Regex::new(EXTENDED_PATTERN).ok()?,
                Regex::new(BASIC_PATTERN).ok()?,
            ])
        })
        .as_ref()
}

/// Parses a datetime string per the profile above → epoch millis + optional RFC 9557 view zone.
/// Locale-formatted strings (e.g. `07/10/2026`) are deliberately **not** guessed.
fn parse_date_str(text: &str) -> Result<(i64, Option<String>), String> {
    let cannot = || format!("cannot parse date: '{text}'");
    let trimmed = text.trim();
    let [date, extended, basic] = profile_patterns().ok_or_else(cannot)?;
    if let Some(caps) = date.captures(trimmed) {
        let ms = canonical_date(&caps)
            .and_then(|canonical| Pieces::parse(&canonical).ok().map(|pieces| pieces.date()))
            .and_then(|day| civil_ms(day.to_datetime(Time::midnight())).ok())
            .ok_or_else(cannot)?;
        return Ok((ms, None));
    }
    let canonical = extended
        .captures(trimmed)
        .or_else(|| basic.captures(trimmed))
        .and_then(|caps| canonical_date_time(&caps))
        .ok_or_else(cannot)?;
    parse_canonical(&canonical, &cannot)
}

/// Rebuilds a captured extended or basic date as `YYYY-MM-DD` (pure reshaping of digits).
fn canonical_date(caps: &Captures<'_>) -> Option<String> {
    let month = caps.name("mo").or_else(|| caps.name("bmo"))?;
    let day = caps.name("d").or_else(|| caps.name("bd"))?;
    Some(format!(
        "{}-{}-{}",
        caps.name("y")?.as_str(),
        month.as_str(),
        day.as_str()
    ))
}

/// Rebuilds captured date-time text as canonical RFC 3339/9557 (`YYYY-MM-DDTHH:MM:SS[.f]` then `Z`
/// or `±HH:MM`, then any suffix). Pure reshaping of the captured digits — no value is interpreted.
fn canonical_date_time(caps: &Captures<'_>) -> Option<String> {
    let offset = match caps.name("sign") {
        Some(sign) => {
            let minutes = caps.name("om").map_or("00", |om| om.as_str());
            format!("{}{}:{minutes}", sign.as_str(), caps.name("oh")?.as_str())
        }
        None => "Z".to_owned(),
    };
    let fraction = caps.name("f").map_or_else(String::new, |digits| {
        let all = digits.as_str();
        format!(".{}", all.get(..MAX_FRACTION_DIGITS).unwrap_or(all))
    });
    let suffix = caps.name("sfx").map_or("", |sfx| sfx.as_str());
    Some(format!(
        "{}-{}-{}T{}:{}:{}{fraction}{offset}{suffix}",
        caps.name("y")?.as_str(),
        caps.name("mo")?.as_str(),
        caps.name("d")?.as_str(),
        caps.name("h")?.as_str(),
        caps.name("mi")?.as_str(),
        caps.name("s")?.as_str(),
    ))
}

/// Parses a canonical RFC 3339/9557 string. jiff's Temporal parser does **all** value parsing and
/// validation (calendar dates, hour/minute/second ranges, offsets, `:60` → `:59`, RFC 9557 suffix
/// syntax, rejecting unknown critical `[!...]` tags); the pieces are combined without going through
/// `Timestamp`, so the whole range is accepted. Sub-millisecond fractions truncate toward the past.
///
/// RFC 9557 zone suffix: the zone becomes the value's view. It is held to the strict reading of the
/// RFC — a numeric offset that disagrees with the zone at that instant is rejected, critical or not
/// — except that `Z`/`-00:00` mean "local offset unknown", so the zone alone decides the view.
/// Numeric-offset suffixes (`[+08:45]`) are rejected: a view is always an IANA zone.
fn parse_canonical(
    canonical: &str,
    cannot: &dyn Fn() -> String,
) -> Result<(i64, Option<String>), String> {
    let pieces = Pieces::parse(canonical).map_err(|_err| cannot())?;
    let local = pieces.date().to_datetime(pieces.time().ok_or_else(cannot)?);
    let piece_offset = pieces.offset().ok_or_else(cannot)?;
    let offset = piece_offset.to_numeric_offset();
    // The instant is computed only once the offset that applies is known (see the zone branch).
    let instant_at = |applied: Offset| {
        local
            .checked_sub(SignedDuration::from_secs(i64::from(applied.seconds())))
            .map_err(|_err| cannot())
            .and_then(|utc| civil_ms(utc).map_err(|_err| cannot()))
    };
    let Some(annotation) = pieces.time_zone_annotation() else {
        return Ok((instant_at(offset)?, None));
    };
    let TimeZoneAnnotationKind::Named(annotated) = annotation.kind() else {
        return Err(format!(
            "{}: numeric-offset zone suffixes are not supported; use an IANA zone name",
            cannot()
        ));
    };
    let name = annotated.as_str();
    let tz = parse_zone(name)?;
    if is_unknown_local_offset(piece_offset) {
        // The instant is stated outright; the zone only decides the view.
        let ms = instant_at(offset)?;
        let _: (DateTime, Offset) = local_at(ms, &tz)?;
        return Ok((ms, Some(name.to_owned())));
    }
    let exact = zone_offset_matching(&tz, local, offset).ok_or_else(|| {
        format!(
            "{}: offset {} does not match zone '{name}' at that local time",
            cannot(),
            rfc3339_offset(offset.seconds()),
        )
    })?;
    let zoned_ms = instant_at(exact)?;
    let _: (DateTime, Offset) = local_at(zoned_ms, &tz)?;
    Ok((zoned_ms, Some(name.to_owned())))
}

/// The offset `tz` can have at wall-clock `local` that the string's `offset` denotes: equal to it,
/// or — for historic local-mean-time offsets with seconds, which RFC 3339 cannot express — equal
/// to it once rounded to the minute the way [`rfc3339_offset`] renders it (Temporal's rule). The
/// zone's exact offset is returned so the instant round-trips exactly. `None` → inconsistent
/// (including a local time that falls in a gap, which no offset of the zone can produce).
fn zone_offset_matching(tz: &TimeZone, local: DateTime, offset: Offset) -> Option<Offset> {
    let candidates = match tz.to_ambiguous_timestamp(local).offset() {
        AmbiguousOffset::Unambiguous { offset: only } => [Some(only), None],
        AmbiguousOffset::Fold { before, after } => [Some(before), Some(after)],
        AmbiguousOffset::Gap { .. } => [None, None],
    };
    candidates.into_iter().flatten().find(|candidate| {
        *candidate == offset
            || rounded_offset_minutes(candidate.seconds()).checked_mul(60) == Some(offset.seconds())
    })
}

/// RFC 3339 §4.3 / RFC 9557 §2: `Z` and `-00:00` state the UTC instant while leaving the local
/// offset unknown, so they never conflict with a zone suffix.
fn is_unknown_local_offset(offset: PiecesOffset) -> bool {
    match offset {
        PiecesOffset::Zulu => true,
        PiecesOffset::Numeric(numeric) => numeric.offset() == Offset::UTC && numeric.is_negative(),
        // Any offset form a future jiff adds is treated as known — the strict side.
        _ => false,
    }
}

/// Builds an instant from `{parts:{year,month,day,hour?,minute?,second?,millisecond?}, zone?}`,
/// interpreting the parts in `zone` (UTC when absent) → epoch milliseconds.
fn datetime_from(payload: &Value) -> Result<Value, String> {
    let parts = payload
        .get("parts")
        .ok_or_else(|| "missing 'parts'".to_owned())?;
    let year = in_range(part_i64(parts, "year", 0)?)?;
    let month = in_range(part_u32(parts, "month", 1)?)?;
    let day = in_range(part_u32(parts, "day", 1)?)?;
    let hour = in_range(part_u32(parts, "hour", 0)?)?;
    let minute = in_range(part_u32(parts, "minute", 0)?)?;
    let second = in_range(part_u32(parts, "second", 0)?)?;
    let nanos = in_range::<i32, _>(part_u32(parts, "millisecond", 0)?)?
        .checked_mul(NANOS_PER_MILLI)
        .ok_or_else(|| PARTS_OUT_OF_RANGE.to_owned())?;
    let date = Date::new(year, month, day).map_err(|_err| PARTS_OUT_OF_RANGE.to_owned())?;
    let time =
        Time::new(hour, minute, second, nanos).map_err(|_err| PARTS_OUT_OF_RANGE.to_owned())?;
    let tz = resolve_zone(payload)?;
    Ok(Value::from(from_local(
        &tz,
        date.to_datetime(time),
        Gap::Reject,
    )?))
}

/// Narrows a date/time part to the width jiff's constructors take.
fn in_range<T: TryFrom<S>, S>(value: S) -> Result<T, String> {
    T::try_from(value).map_err(|_err| PARTS_OUT_OF_RANGE.to_owned())
}

/// Reads an optional integer `key` from a parts object, defaulting when absent.
fn part_i64(parts: &Value, key: &str, default: i64) -> Result<i64, String> {
    parts.get(key).map_or(Ok(default), |val| {
        val.as_i64()
            .ok_or_else(|| format!("'{key}' must be an integer"))
    })
}

/// Reads an optional non-negative integer `key` as a `u32`, defaulting when absent.
fn part_u32(parts: &Value, key: &str, default: u32) -> Result<u32, String> {
    parts.get(key).map_or(Ok(default), |val| {
        val.as_i64()
            .and_then(|num| u32::try_from(num).ok())
            .ok_or_else(|| format!("'{key}' must be a non-negative integer"))
    })
}

/// Shifts `{ms, zone?}` by `months` and `days` on the view's **local calendar** (wall-clock time
/// kept; months first, end-of-month-clamped: Jan 31 + 1 month → Feb 28/29), then by `fixed_ms` of
/// exact elapsed time — the ISO 8601 / RFC 5545 duration semantics Temporal's `ZonedDateTime.add`
/// implements. A calendar result that lands in a DST gap moves forward by the gap; one in a fold
/// takes the earlier instant (RFC 5545 / Temporal "compatible"). Without a zone the calendar is
/// UTC's. `months` carries years (`years*12 + months`), `days` carries weeks; all signed. Overflow
/// or leaving the supported range → error.
fn datetime_add(payload: &Value) -> Result<Value, String> {
    let ms = field_i64(payload, "ms")?;
    let months = field_i64(payload, "months")?;
    let days = field_i64(payload, "days")?;
    let fixed_ms = field_i64(payload, "fixed_ms")?;
    let calendar_ms = if months == 0 && days == 0 {
        // No calendar step: never re-resolve the wall clock (a fold's later instant must stay put).
        ms
    } else {
        let tz = resolve_zone(payload)?;
        let (local, _offset) = local_at(ms, &tz)?;
        let span = Span::new()
            .try_months(months)
            .map_err(|_err| "month arithmetic overflow".to_owned())?
            .try_days(days)
            .map_err(|_err| "day arithmetic overflow".to_owned())?;
        let shifted = local
            .checked_add(span)
            .map_err(|_err| "datetime arithmetic overflow".to_owned())?;
        from_local(&tz, shifted, Gap::MoveForward)
            .map_err(|_err| "datetime arithmetic overflow".to_owned())?
    };
    let out = calendar_ms
        .checked_add(fixed_ms)
        .ok_or_else(|| "datetime arithmetic overflow".to_owned())?;
    // Confirm the result stays representable so downstream formatting can't fail.
    let _: DateTime = utc_civil(out).map_err(|_err| "datetime arithmetic overflow".to_owned())?;
    Ok(Value::from(out))
}

/// What to do when a local wall-clock time falls in a DST gap (does not exist in the zone).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gap {
    /// Fail — the caller named a time that does not exist (`from`).
    Reject,
    /// Read it with the pre-transition offset, i.e. move forward by the gap (arithmetic results).
    MoveForward,
}

/// Returns the full calendar-component bundle for a `ms` instant, resolved in the optional `zone`
/// (UTC when absent): components, ISO weekday/week, quarter, day-of-year, days-in-month.
fn datetime_parts(payload: &Value) -> Result<Value, String> {
    let (local, _offset) = local_at(field_i64(payload, "ms")?, &resolve_zone(payload)?)?;
    let iso = local.iso_week_date();
    Ok(serde_json::json!({
        "year": local.year(),
        "month": local.month(),
        "day": local.day(),
        "hour": local.hour(),
        "minute": local.minute(),
        "second": local.second(),
        "millisecond": local.millisecond(),
        "weekday": local.weekday().to_monday_one_offset(),
        "quarter": quarter_of(local.month())?,
        "day_of_year": local.day_of_year(),
        "iso_week": { "week": iso.week(), "week_year": iso.year() },
        "days_in_month": local.days_in_month(),
    }))
}

/// The calendar quarter (1–4) of a month (1–12).
fn quarter_of(month: i8) -> Result<i8, String> {
    month
        .checked_sub(1)
        .and_then(|zero_based| zero_based.checked_div(3))
        .and_then(|qtr| qtr.checked_add(1))
        .ok_or_else(|| "quarter computation overflow".to_owned())
}

/// Returns the period boundary (`start`/`end`) for `{ms, unit, zone?}` as epoch millis, computed
/// in the optional `zone` (UTC when absent). `unit` ∈ `day|week|month|quarter|year`.
fn datetime_boundary(payload: &Value, end: bool) -> Result<Value, String> {
    let unit = field_str(payload, "unit")?;
    let tz = resolve_zone(payload)?;
    let (local, _offset) = local_at(field_i64(payload, "ms")?, &tz)?;
    let target = boundary_date(local.date(), unit, end)?;
    let time = if end {
        Time::new(23, 59, 59, 999_000_000)
    } else {
        Ok(Time::midnight())
    }
    .map_err(|_err| "invalid boundary time".to_owned())?;
    Ok(Value::from(from_local(
        &tz,
        target.to_datetime(time),
        Gap::Reject,
    )?))
}

/// The boundary calendar date for `unit` (start, or end when `end`), given the local date.
fn boundary_date(date: Date, unit: &str, end: bool) -> Result<Date, String> {
    match unit {
        "day" => Ok(date),
        "week" => week_boundary(date, end),
        "month" => Ok(if end {
            date.last_of_month()
        } else {
            date.first_of_month()
        }),
        "quarter" => quarter_boundary(date, end),
        "year" => Ok(if end {
            date.last_of_year()
        } else {
            date.first_of_year()
        }),
        other => Err(format!("unknown boundary unit: '{other}'")),
    }
}

/// Monday of `date`'s ISO week, or the following Sunday when `end`.
fn week_boundary(date: Date, end: bool) -> Result<Date, String> {
    let back = i64::from(date.weekday().to_monday_zero_offset());
    let forward = if end { 6 } else { 0 };
    date.checked_sub(Span::new().days(back))
        .and_then(|monday| monday.checked_add(Span::new().days(forward)))
        .map_err(|_err| "week boundary out of range".to_owned())
}

/// The first (or last, when `end`) day of `date`'s calendar quarter.
fn quarter_boundary(date: Date, end: bool) -> Result<Date, String> {
    let first_month = quarter_of(date.month())?
        .checked_sub(1)
        .and_then(|zero_based| zero_based.checked_mul(3))
        .and_then(|mon| mon.checked_add(1))
        .ok_or_else(|| "quarter boundary out of range".to_owned())?;
    let month = if end {
        first_month
            .checked_add(2)
            .ok_or_else(|| "quarter boundary out of range".to_owned())?
    } else {
        first_month
    };
    let anchored = Date::new(date.year(), month, 1)
        .map_err(|_err| "quarter boundary out of range".to_owned())?;
    Ok(if end {
        anchored.last_of_month()
    } else {
        anchored
    })
}

/// Formats a `ms` instant as RFC 3339 — `Z` in UTC (no `zone`); for a zone, its offset plus the
/// RFC 9557 `[zone]` suffix, so the view survives a round trip through `parse`. Fractional seconds
/// appear only when non-zero, as 3 digits. The range guarantees a 4-digit year.
fn datetime_iso(payload: &Value) -> Result<Value, String> {
    let ms = field_i64(payload, "ms")?;
    let zone = payload.get("zone").and_then(Value::as_str);
    let tz = zone.map_or(Ok(TimeZone::UTC), parse_zone)?;
    let (local, utc_offset) = local_at(ms, &tz)?;
    let offset = zone.map_or_else(
        || "Z".to_owned(),
        |name| format!("{}[{name}]", rfc3339_offset(utc_offset.seconds())),
    );
    let millis = local.millisecond();
    let fraction = if millis == 0 {
        String::new()
    } else {
        format!(".{millis:03}")
    };
    Ok(Value::String(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{fraction}{offset}",
        local.year(),
        local.month(),
        local.day(),
        local.hour(),
        local.minute(),
        local.second(),
    )))
}

/// Renders a UTC offset as `±HH:MM`, rounding any sub-minute remainder (historic LMT offsets,
/// which RFC 3339 cannot express) to the nearest minute, half away from zero.
fn rfc3339_offset(seconds: i32) -> String {
    let minutes = rounded_offset_minutes(seconds);
    let sign = if minutes < 0 { '-' } else { '+' };
    let magnitude = minutes.unsigned_abs();
    format!("{sign}{:02}:{:02}", magnitude / 60, magnitude % 60)
}

/// A UTC offset in whole minutes, rounded half away from zero (`+00:09:21` → `+9`).
fn rounded_offset_minutes(seconds: i32) -> i32 {
    let magnitude =
        i32::try_from(seconds.unsigned_abs().saturating_add(30) / 60).unwrap_or(i32::MAX);
    if seconds < 0 {
        magnitude.saturating_neg()
    } else {
        magnitude
    }
}

/// Formats `{ms, pattern, zone?}` with a locale-neutral numeric token dialect (`YYYY MM DD HH mm ss
/// SSS YY`). Any other character is a literal — no locale-language month/day names are produced.
fn datetime_format(payload: &Value) -> Result<Value, String> {
    let (local, _offset) = local_at(field_i64(payload, "ms")?, &resolve_zone(payload)?)?;
    let pattern = field_str(payload, "pattern")?;
    Ok(Value::String(render_pattern(pattern, &local)))
}

/// Substitutes the numeric field tokens in `pattern` with zero-padded values from `local`,
/// greedily matching the longest token first; unmatched characters pass through verbatim.
fn render_pattern(pattern: &str, local: &DateTime) -> String {
    let year = local.year();
    let two_digit_year = year.rem_euclid(100);
    let tokens: [(&str, String); 8] = [
        ("YYYY", format!("{year:04}")),
        ("SSS", format!("{:03}", local.millisecond())),
        ("YY", format!("{two_digit_year:02}")),
        ("MM", format!("{:02}", local.month())),
        ("DD", format!("{:02}", local.day())),
        ("HH", format!("{:02}", local.hour())),
        ("mm", format!("{:02}", local.minute())),
        ("ss", format!("{:02}", local.second())),
    ];
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern;
    'scan: while !rest.is_empty() {
        for (token, value) in &tokens {
            if let Some(tail) = rest.strip_prefix(token) {
                out.push_str(value);
                rest = tail;
                continue 'scan;
            }
        }
        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            out.push(ch);
            rest = chars.as_str();
        }
    }
    out
}

/// Computes `a - b` and breaks the gap into days/hours/minutes/seconds.
fn datetime_diff(payload: &Value) -> Result<Value, String> {
    let first = field_i64(payload, "a")?;
    let second = field_i64(payload, "b")?;
    let total_ms = first
        .checked_sub(second)
        .ok_or_else(|| "datetime diff overflow".to_owned())?;
    let total_seconds = total_ms
        .checked_div(MILLIS_PER_SECOND)
        .ok_or_else(|| "timestamp overflow".to_owned())?;
    let (days, hours, minutes, seconds) = split_duration(total_seconds.unsigned_abs())?;
    Ok(serde_json::json!({
        "total_ms": total_ms,
        "total_seconds": total_seconds,
        "days": days,
        "hours": hours,
        "minutes": minutes,
        "seconds": seconds,
    }))
}

/// Epoch millis → the UTC civil datetime, erroring outside the civil range.
fn utc_civil(ms: i64) -> Result<DateTime, String> {
    EPOCH
        .checked_add(SignedDuration::from_millis(ms))
        .map_err(|_err| OUT_OF_RANGE.to_owned())
        .and_then(supported)
}

/// Passes `civil` through when it lies within the supported range (years 0000..=9999).
fn supported(civil: DateTime) -> Result<DateTime, String> {
    if (MIN_CIVIL..=MAX_CIVIL).contains(&civil) {
        Ok(civil)
    } else {
        Err(OUT_OF_RANGE.to_owned())
    }
}

/// A UTC civil datetime → epoch millis, flooring any sub-millisecond part (toward the past, so
/// pre-1970 instants round the same way as post-1970 ones) **before** the range check, so the last
/// millisecond of 9999 with extra fraction digits is still in range.
fn civil_ms(utc: DateTime) -> Result<i64, String> {
    let ms = EPOCH
        .duration_until(utc)
        .as_nanos()
        .checked_div_euclid(i128::from(NANOS_PER_MILLI))
        .and_then(|floored| i64::try_from(floored).ok())
        .ok_or_else(|| OUT_OF_RANGE.to_owned())?;
    utc_civil(ms).map(|_dt| ms)
}

/// The local civil datetime and UTC offset of instant `ms` in `tz`.
fn local_at(ms: i64, tz: &TimeZone) -> Result<(DateTime, Offset), String> {
    let offset = offset_at(tz, ms)?;
    let local = utc_civil(ms)?
        .checked_add(SignedDuration::from_secs(i64::from(offset.seconds())))
        .map_err(|_err| OUT_OF_RANGE.to_owned())
        .and_then(supported)?;
    Ok((local, offset))
}

/// The UTC offset `tz` observes at instant `ms`. jiff's `Timestamp` (needed for the lookup) stops
/// ~2h inside the civil range, so the lookup instant is clamped into it. The clamp only bites in
/// the first/last hours of years -9999/9999, where no zone has a transition (DST rules never fire
/// on Dec 30–31 or Jan 1–2), so the offset is unchanged.
fn offset_at(tz: &TimeZone, ms: i64) -> Result<Offset, String> {
    let probe = ms.clamp(
        Timestamp::MIN.as_millisecond(),
        Timestamp::MAX.as_millisecond(),
    );
    Timestamp::from_millisecond(probe)
        .map(|instant| tz.to_offset(instant))
        .map_err(|_err| OUT_OF_RANGE.to_owned())
}

/// Resolves the optional IANA `zone` field to a timezone (UTC when absent). Unknown name → error.
fn resolve_zone(payload: &Value) -> Result<TimeZone, String> {
    payload
        .get("zone")
        .and_then(Value::as_str)
        .map_or(Ok(TimeZone::UTC), parse_zone)
}

/// Parses an IANA timezone name against the compiled-in tzdb (never the host's zoneinfo, so results
/// don't depend on the machine). Names are **case-sensitive**: the name is kept on the value and
/// flows into outputs, and downstream consumers (Java `ZoneId`, Python `zoneinfo` on Linux) reject
/// a mis-cased name — so `asia/tokyo` fails here with a hint instead of failing there.
fn parse_zone(name: &str) -> Result<TimeZone, String> {
    let tz = TimeZone::get(name).map_err(|_err| format!("unknown timezone: '{name}'"))?;
    if is_known_zone_name(name) {
        Ok(tz)
    } else {
        Err(tz.iana_name().map_or_else(
            || format!("unknown timezone: '{name}'"),
            |canonical| format!("unknown timezone: '{name}' (did you mean '{canonical}'?)"),
        ))
    }
}

/// True when `name` is spelled exactly (case included) as an entry of the compiled-in tzdb.
fn is_known_zone_name(name: &str) -> bool {
    static NAMES: OnceLock<HashSet<String>> = OnceLock::new();
    NAMES
        .get_or_init(|| {
            tz::db()
                .available()
                .map(|entry| entry.to_string())
                .collect()
        })
        .contains(name)
}

/// Localizes a civil datetime into `tz` and returns its epoch millis. A fold (DST fall-back)
/// takes the earlier instant; a gap (a local time that does not exist) follows `gap`.
fn from_local(tz: &TimeZone, local: DateTime, gap: Gap) -> Result<i64, String> {
    let offset = match tz.to_ambiguous_timestamp(supported(local)?).offset() {
        AmbiguousOffset::Unambiguous { offset } => offset,
        // The pre-transition offset is the larger one on a fall-back, i.e. the earlier instant; on
        // a spring-forward it is the smaller one, which reads the missing time as later.
        AmbiguousOffset::Fold { before, .. } => before,
        AmbiguousOffset::Gap { before, .. } if gap == Gap::MoveForward => before,
        AmbiguousOffset::Gap { .. } => {
            return Err("local time does not exist in the given zone".to_owned());
        }
    };
    let utc = local
        .checked_sub(SignedDuration::from_secs(i64::from(offset.seconds())))
        .map_err(|_err| OUT_OF_RANGE.to_owned())?;
    civil_ms(utc)
}

/// Breaks an absolute second count into (days, hours, minutes, seconds).
fn split_duration(total_seconds: u64) -> Result<(u64, u64, u64, u64), String> {
    let (days, after_days) = divmod(total_seconds, SECONDS_PER_DAY)?;
    let (hours, after_hours) = divmod(after_days, SECONDS_PER_HOUR)?;
    let (minutes, seconds) = divmod(after_hours, SECONDS_PER_MINUTE)?;
    Ok((days, hours, minutes, seconds))
}

/// Checked `(value / unit, value % unit)`.
fn divmod(value: u64, unit: u64) -> Result<(u64, u64), String> {
    let quot = value
        .checked_div(unit)
        .ok_or_else(|| "duration overflow".to_owned())?;
    let rem = value
        .checked_rem(unit)
        .ok_or_else(|| "duration overflow".to_owned())?;
    Ok((quot, rem))
}

#[cfg(test)]
mod datetime_profile_tests {
    //! Property tests for the `datetime` domain, driven through `datetime_dispatch` directly: the
    //! central guarantee is that **every string `iso` emits parses back to the same value** — the
    //! same instant, and for a zoned view the same zone — across the whole supported range, many
    //! zones (half-hour, 45-minute, 30-minute-DST, negative-DST, +14/-11, historic LMT), and every
    //! DST transition of a year.

    use super::{datetime_dispatch, profile_patterns};
    use serde_json::{Value, json};

    /// `0000-01-01T00:00:00Z`.
    const MIN_MS: i64 = -62_167_219_200_000;
    /// `9999-12-31T23:59:59.999Z`.
    const MAX_MS: i64 = 253_402_300_799_999;
    /// One day of milliseconds — zoned views within this of an edge may leave the range.
    const DAY_MS: i64 = 86_400_000;

    const ZONES: [&str; 16] = [
        "UTC",
        "Asia/Tokyo",
        "America/New_York",
        "Europe/Paris",
        "Europe/London",
        "Europe/Dublin",
        "Australia/Lord_Howe",
        "Asia/Kolkata",
        "Asia/Kathmandu",
        "America/St_Johns",
        "Pacific/Chatham",
        "Pacific/Kiritimati",
        "Pacific/Pago_Pago",
        "Africa/Casablanca",
        "America/Sao_Paulo",
        "Antarctica/Troll",
    ];

    fn iso(ms: i64, zone: Option<&str>) -> Result<String, String> {
        let payload = match zone {
            Some(name) => json!({ "ms": ms, "zone": name }),
            None => json!({ "ms": ms }),
        };
        datetime_dispatch("iso", &payload).map(|out| out.as_str().unwrap().to_owned())
    }

    fn parse(text: &str) -> Result<(i64, Option<String>), String> {
        let out = datetime_dispatch("parse", &json!({ "input": text }))?;
        let zone = match &out["zone"] {
            Value::String(name) => Some(name.clone()),
            _ => None,
        };
        Ok((out["ms"].as_i64().unwrap(), zone))
    }

    /// splitmix64 — a fixed-seed generator so failures reproduce.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        fn instant(&mut self) -> i64 {
            let span = u64::try_from(MAX_MS - MIN_MS + 1).unwrap();
            MIN_MS + i64::try_from(self.next() % span).unwrap()
        }
    }

    /// Asserts the round-trip guarantee for one instant: UTC output, its ISO 8601 basic-format
    /// rewrite, and every zone's RFC 9557 output (and its suffix-less RFC 3339 prefix, where the
    /// offset has no seconds) all parse back exactly.
    fn assert_round_trips(ms: i64) {
        let utc = iso(ms, None).unwrap();
        assert_eq!(parse(&utc), Ok((ms, None)), "UTC {utc}");
        let basic = utc.replace(['-', ':'], "");
        assert_eq!(parse(&basic), Ok((ms, None)), "basic {basic}");
        for zone in ZONES {
            match iso(ms, Some(zone)) {
                Ok(text) => {
                    assert_eq!(parse(&text), Ok((ms, Some(zone.to_owned()))), "{text}");
                }
                Err(err) => assert!(
                    (ms < MIN_MS + DAY_MS || ms > MAX_MS - DAY_MS) && err.contains("out of range"),
                    "{ms} in {zone}: {err}"
                ),
            }
        }
    }

    #[test]
    fn patterns_compile() {
        assert!(profile_patterns().is_some());
    }

    #[test]
    fn edges_round_trip() {
        for ms in [MIN_MS, MIN_MS + 1, -1, 0, 1, MAX_MS - 1, MAX_MS] {
            assert_round_trips(ms);
        }
        assert!(iso(MIN_MS - 1, None).is_err() && iso(MAX_MS + 1, None).is_err());
    }

    #[test]
    fn random_instants_round_trip() {
        let mut rng = Rng(0x5EED_DA7E);
        for _ in 0..4_000 {
            assert_round_trips(rng.instant());
        }
    }

    /// Every half hour of 2026 (both DST transitions everywhere, including both occurrences of each
    /// fold) plus every 15 minutes across Europe/Paris's pre-1911 LMT era boundary.
    #[test]
    fn dst_and_lmt_transitions_round_trip() {
        let start_2026 = 1_767_225_600_000_i64;
        for step in 0..17_520_i64 {
            assert_round_trips(start_2026 + step * 1_800_000);
        }
        let paris_1911 = -1_855_958_901_000_i64; // 1911-03-11 (LMT → WET), ± 2 days
        for step in -192..192_i64 {
            assert_round_trips(paris_1911 + step * 900_000);
        }
    }
}
