//! The always-on runtime standard library for the sandbox, under `$std`.
//!
//! Pure, zero-I/O helpers grouped at `$std.crypto` (hashing, HMAC, UUID, encoding), plus the
//! operator surfaces `$std.env` / `$std.secrets`. Pure like `$`/`$std.decimal` — crypto is always
//! injected, no config, no per-op metering.
//!
//! Date/time is **not** here: it lives in the first-class top-level `$std.datetime`
//! value-util (`js/datetime.js`), whose calendar/timezone math is served by the
//! `datetime`, `date`, `duration` and `business` domains of this same `__sys` bridge
//! (submodules `sys/datetime.rs`, `sys/date.rs`, `sys/duration.rs`, `sys/business.rs`).
//! The crypto surface is grouped under `$std.crypto`.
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

use std::collections::HashMap;
use std::error::Error;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use rquickjs::object::Property;
use rquickjs::{Ctx, Function, Object, Value as JsValue};
use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256, Sha512};
use uuid::Uuid;

use crate::sandbox;

mod business;
mod date;
mod datetime;
mod duration;

use business::business_dispatch;
use date::date_dispatch;
use datetime::datetime_dispatch;
use duration::duration_dispatch;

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
pub(crate) const SYS_WRAPPER: &str = include_str!("../js/sys.js");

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
    deterministic: bool,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let secrets = sys_config.map(SysConfig::secret_store).unwrap_or_default();

    let sys_fn = Function::new(
        qctx.clone(),
        move |domain: String, op: String, payload: String| -> String {
            match dispatch(&domain, &op, &payload, &secrets, deterministic) {
                Ok(value) => value_json(&value),
                Err(err) => sandbox::error_json(&err),
            }
        },
    )?
    .with_name("__sys")?;

    qctx.globals().prop("__sys", Property::from(sys_fn))?;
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
    register_native(qctx, sys_config, false)?;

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
///
/// Under the deterministic profile the two ambient ops (`datetime.now`, `crypto.uuid`) are refused
/// here, at the bridge, so a script calling `__sys` directly cannot bypass the JS-side prune.
fn dispatch(
    domain: &str,
    op: &str,
    payload: &str,
    secrets: &SecretStore,
    deterministic: bool,
) -> Result<Value, String> {
    if deterministic && matches!((domain, op), ("datetime", "now") | ("crypto", "uuid")) {
        return Err(format!(
            "{domain}.{op} is not available in the deterministic profile"
        ));
    }
    let parsed: Value =
        serde_json::from_str(payload).map_err(|err| format!("invalid payload: {err}"))?;
    match domain {
        "business" => business_dispatch(op, &parsed),
        "crypto" => crypto_dispatch(op, &parsed, secrets),
        "date" => date_dispatch(op, &parsed),
        "datetime" => datetime_dispatch(op, &parsed),
        "duration" => duration_dispatch(op, &parsed),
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
pub(super) fn field_str<'a>(payload: &'a Value, key: &str) -> Result<&'a str, String> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing string field '{key}'"))
}

/// Reads a required integer field from the payload object.
pub(super) fn field_i64(payload: &Value, key: &str) -> Result<i64, String> {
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
