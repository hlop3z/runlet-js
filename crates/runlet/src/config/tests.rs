//! The fail-closed exposure gate (`check_exposure`): a non-loopback bind requires either a
//! token or the explicit `allow_unauthenticated` opt-out.

use super::guards::reject_removed_sections;
use super::{Config, ServerConfig};
use std::net::{IpAddr, Ipv4Addr};

/// Builds a config with a chosen bind host, token, and opt-out (everything else default).
fn exposure_cfg(host: IpAddr, token: Option<&str>, allow_unauth: bool) -> Config {
    Config {
        server: ServerConfig { host, port: 3000 },
        access_token: token.map(str::to_owned),
        allow_unauthenticated: allow_unauth,
        ..Config::default()
    }
}

/// A loopback bind never needs a token.
#[test]
fn loopback_needs_no_token() {
    let cfg = exposure_cfg(IpAddr::V4(Ipv4Addr::LOCALHOST), None, false);
    assert!(
        cfg.check_exposure().is_ok(),
        "loopback is fine without a token"
    );
}

/// A non-loopback bind with no token and no opt-out refuses to start.
#[test]
fn exposed_without_token_fails_closed() {
    let cfg = exposure_cfg(IpAddr::V4(Ipv4Addr::UNSPECIFIED), None, false);
    assert!(
        cfg.check_exposure().is_err(),
        "0.0.0.0 with no token must refuse to start"
    );
}

/// A token unlocks an exposed bind.
#[test]
fn exposed_with_token_ok() {
    let cfg = exposure_cfg(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)), Some("tok"), false);
    assert!(
        cfg.check_exposure().is_ok(),
        "a token unlocks an exposed bind"
    );
}

/// The explicit opt-out unlocks an exposed bind (auth terminated upstream).
#[test]
fn exposed_with_explicit_optout_ok() {
    let cfg = exposure_cfg(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)), None, true);
    assert!(
        cfg.check_exposure().is_ok(),
        "allow_unauthenticated unlocks an exposed bind"
    );
}

/// The `RUNLET_ACCESS_TOKEN` override sets the token, unlocking an otherwise-exposed bind —
/// the container path where the secret arrives via env, not a baked config file.
#[test]
fn env_token_override_unlocks_exposed_bind() {
    let mut cfg = exposure_cfg(IpAddr::V4(Ipv4Addr::UNSPECIFIED), None, false);
    assert!(
        cfg.check_exposure().is_err(),
        "exposed + no token fails first"
    );
    cfg.apply_auth_overrides(Some("from-env".to_owned()), None);
    assert_eq!(cfg.access_token.as_deref(), Some("from-env"));
    assert!(
        cfg.check_exposure().is_ok(),
        "an env-supplied token unlocks the exposed bind"
    );
}

/// A truthy `RUNLET_ALLOW_UNAUTHENTICATED` sets the opt-out; an empty value never does (so a
/// stray/blank env var can't silently unlock the guard).
#[test]
fn env_allow_unauthenticated_override() {
    let mut cfg = exposure_cfg(IpAddr::V4(Ipv4Addr::UNSPECIFIED), None, false);
    cfg.apply_auth_overrides(None, Some(""));
    assert!(!cfg.allow_unauthenticated, "blank value stays fail-closed");
    cfg.apply_auth_overrides(None, Some("true"));
    assert!(cfg.allow_unauthenticated, "`true` opts out");
    assert!(cfg.check_exposure().is_ok());
}

/// An empty `RUNLET_ACCESS_TOKEN` is ignored (does not blank out a configured token).
#[test]
fn env_empty_token_is_ignored() {
    let mut cfg = exposure_cfg(IpAddr::V4(Ipv4Addr::UNSPECIFIED), Some("configured"), false);
    cfg.apply_auth_overrides(Some(String::new()), None);
    assert_eq!(
        cfg.access_token.as_deref(),
        Some("configured"),
        "an empty env token must not clobber the configured one"
    );
}

/// Truthy parsing is case-insensitive + trimmed; everything else (incl. `0`/`false`) is falsey.
#[test]
fn truthy_parsing() {
    for t in ["1", "true", "TRUE", " yes ", "On"] {
        assert!(super::is_truthy(t), "{t:?} should be truthy");
    }
    for f in ["", "0", "false", "no", "off", "maybe"] {
        assert!(!super::is_truthy(f), "{f:?} should be falsey");
    }
}

/// `timeout_retryable` defaults to `true` and `retry_after_seconds` to the constant default,
/// both in Rust and through serde (a missing key falls back to the same `Default`); a block
/// parses explicit overrides.
#[test]
fn retry_policy_defaults_and_parse() {
    let cfg = Config::default();
    assert!(cfg.timeout_retryable, "timeout retries by default");
    assert_eq!(cfg.retry_after_seconds, super::DEFAULT_RETRY_AFTER_SECONDS);

    let empty = serde_json::from_str::<Config>("{}").unwrap_or_default();
    assert!(
        empty.timeout_retryable,
        "a missing key defaults to retry, not the type-zero false"
    );
    assert_eq!(
        empty.retry_after_seconds,
        super::DEFAULT_RETRY_AFTER_SECONDS
    );

    let json = r#"{"timeout_retryable":false,"retry_after_seconds":30}"#;
    let parsed = serde_json::from_str::<Config>(json).unwrap_or_default();
    assert!(!parsed.timeout_retryable, "explicit opt-out parses");
    assert_eq!(parsed.retry_after_seconds, 30);
}

/// `debug` (SSRF relaxation) on an exposed bind without asserted isolation refuses to start.
#[test]
fn debug_relaxation_exposed_fails_closed() {
    let mut cfg = exposure_cfg(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)), Some("tok"), false);
    cfg.debug = true;
    assert!(
        cfg.check_exposure().is_err(),
        "exposed debug (relaxed SSRF) must refuse without asserted isolation"
    );
}

/// A wildcard `*` host allowlist on an exposed bind without asserted isolation refuses to start.
#[test]
fn wildcard_hosts_exposed_fails_closed() {
    let mut cfg = exposure_cfg(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)), Some("tok"), false);
    cfg.engine.allow_wildcard_hosts = true;
    assert!(
        cfg.check_exposure().is_err(),
        "exposed wildcard host allowlist must refuse without asserted isolation"
    );
}

/// The SSRF relaxation is fine on a loopback bind (local development).
#[test]
fn debug_relaxation_loopback_ok() {
    let mut cfg = exposure_cfg(IpAddr::V4(Ipv4Addr::LOCALHOST), None, false);
    cfg.debug = true;
    assert!(
        cfg.check_exposure().is_ok(),
        "loopback debug relaxation is fine (local testing)"
    );
}

/// Asserting network isolation unlocks an exposed bind with the SSRF guard relaxed.
#[test]
fn ssrf_relaxation_with_isolation_ok() {
    let mut cfg = exposure_cfg(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)), Some("tok"), false);
    cfg.debug = true;
    cfg.assert_network_isolation = true;
    assert!(
        cfg.check_exposure().is_ok(),
        "asserted isolation unlocks an exposed relaxed-SSRF bind"
    );
}

/// A non-relaxed exposed bind (no debug, no wildcard) is unaffected by the SSRF guard.
#[test]
fn no_relaxation_exposed_ok() {
    let cfg = exposure_cfg(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5)), Some("tok"), false);
    assert!(
        cfg.check_exposure().is_ok(),
        "the SSRF guard applies only when a relaxation is active"
    );
}

/// A config file still carrying a removed section (`trusted` or `events`) is refused at load, and
/// the error names the section — never silently ignored.
#[test]
fn removed_sections_fail_to_load() {
    for key in ["trusted", "events"] {
        let raw = serde_json::json!({ key: { "enabled": true } });
        let map = raw.as_object().cloned().unwrap_or_default();
        let result = reject_removed_sections(&map);
        let message = result.err().map(|err| err.to_string()).unwrap_or_default();
        assert!(
            message.contains(&format!("`{key}`")),
            "removed section `{key}` must be refused by name, got: {message:?}"
        );
    }
}

/// A clean config (no removed section) passes the removed-section check and still deserializes.
#[test]
fn clean_config_still_loads() {
    let raw = serde_json::json!({ "debug": false, "assert_network_isolation": true });
    let map = raw.as_object().cloned().unwrap_or_default();
    assert!(reject_removed_sections(&map).is_ok());
    let parsed = serde_json::from_value::<Config>(serde_json::Value::Object(map));
    assert!(parsed.is_ok_and(|cfg| cfg.assert_network_isolation));
}

/// Writes `json` to a unique temp `config.json` and loads it through [`Config::load`], returning
/// the load result's error text on failure.
fn load_json(name: &str, json: &str) -> Result<Config, String> {
    let dir = std::env::temp_dir().join(format!("runlet-cfg-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("config.json");
    std::fs::write(&path, json).map_err(|e| e.to_string())?;
    let result = Config::load(&path).map_err(|e| e.to_string());
    drop(std::fs::remove_dir_all(&dir));
    result
}

/// No `currencies` key leaves the table unresolved so the engine uses the built-in defaults.
#[test]
fn currencies_absent_means_builtin() {
    let cfg = load_json("absent", "{}").expect("empty config loads");
    assert!(cfg.currency_table.is_none());
}

/// A `disable` list resolves into a table that no longer carries the disabled code.
#[test]
fn currencies_disable_loads() {
    let cfg = load_json("disable", r#"{"currencies":{"disable":["USD"]}}"#).expect("loads");
    let table = cfg.currency_table.expect("table resolved");
    assert!(!table.contains("USD"));
    assert!(table.contains("EUR"));
}

/// `allow` and `disable` are mutually exclusive.
#[test]
fn currencies_allow_and_disable_refuse() {
    let err = load_json(
        "both",
        r#"{"currencies":{"allow":["USD"],"disable":["EUR"]}}"#,
    )
    .expect_err("must refuse");
    assert!(err.contains("not both"), "got: {err}");
}

/// Added codes must be uppercase ISO-shaped.
#[test]
fn currencies_rejects_lowercase_code() {
    let err = load_json("lower", r#"{"currencies":{"add":{"usd":2}}}"#).expect_err("must refuse");
    assert!(err.contains("invalid currency code"), "got: {err}");
}

/// `default_currency` must be in the effective set.
#[test]
fn default_currency_must_be_in_set() {
    let err = load_json(
        "dc-missing",
        r#"{"default_currency":"EUR","currencies":{"allow":["USD"]}}"#,
    )
    .expect_err("must refuse");
    assert!(
        err.contains("default_currency `EUR` is not in the configured currencies"),
        "got: {err}"
    );
}

/// The membership check uppercases `default_currency`, matching construction.
#[test]
fn default_currency_is_uppercased_for_check() {
    let cfg = load_json(
        "dc-lower",
        r#"{"default_currency":"usd","currencies":{"allow":["USD"]}}"#,
    );
    assert!(cfg.is_ok(), "got: {:?}", cfg.err());
}

/// With no `currencies` key, `default_currency` is checked against the built-in table.
#[test]
fn default_currency_checked_against_builtin() {
    assert!(load_json("dc-ok", r#"{"default_currency":"USD"}"#).is_ok());
    let err = load_json("dc-bad", r#"{"default_currency":"ZZZ"}"#).expect_err("must refuse");
    assert!(
        err.contains("not in the configured currencies"),
        "got: {err}"
    );
}
