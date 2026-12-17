//! Boot-time safety gates and config loading for [`Config`].
//!
//! The fail-closed startup guards (`check_exposure` and its SSRF-relaxation sub-check) plus the
//! file/env load path, which also rejects config sections that were removed. Split from
//! the struct definitions in the parent module so the policy logic reads on its own; the guards
//! operate on the `pub(crate)` fields declared next door.

use std::env;
use std::error::Error;
use std::fs;
use std::path::Path;

use runlet_core::currency::{CurrencyConfig, CurrencyTable};
use serde_json::{Map, Value};

use super::{Config, is_truthy};

/// Top-level config sections that were removed (drop-edge-trust) together with what now owns the
/// responsibility. A config still carrying one is refused at load rather than silently ignored, so
/// an operator never believes the box enforces identity, quota or per-tenant events when it no
/// longer does.
const REMOVED_SECTIONS: [(&str, &str); 2] = [
    (
        "trusted",
        "trusted-identity mode (identity headers, signed contract, member authz, principal-kind \
         admission, per-tenant quota) was removed; the gateway in front of the box owns identity, \
         authorization and quota. Send `X-Partition-Key` per tenant, and move \
         `trusted.assert_network_isolation` to a top-level `assert_network_isolation`",
    ),
    (
        "events",
        "per-tenant usage/audit/log events were removed; meter from the response `meta` and \
         Prometheus `/metrics`, and route the response `logs` from the gateway",
    ),
];

/// Refuses a raw config object that still carries a removed top-level section (see
/// [`REMOVED_SECTIONS`]), naming the section and what replaced it.
///
/// # Errors
///
/// Returns an error for the first removed section present.
pub(super) fn reject_removed_sections(
    raw: &Map<String, Value>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if let Some((key, why)) = REMOVED_SECTIONS
        .iter()
        .find(|&&(key, _why)| raw.contains_key(key))
    {
        return Err(format!(
            "refusing to start: config section `{key}` is no longer supported: {why}."
        )
        .into());
    }
    Ok(())
}

impl Config {
    /// Fail-closed start gate: refuse to bind a **non-loopback** address with no
    /// `access_token` unless the operator explicitly set `allow_unauthenticated` (auth
    /// terminated upstream). A loopback bind is always fine. Keeps a misconfigured
    /// deployment from silently exposing an unauthenticated arbitrary-code executor.
    ///
    /// # Errors
    ///
    /// Returns an error describing the missing gate when the bind is exposed and neither a
    /// token nor the explicit opt-out is present.
    pub(crate) fn check_exposure(&self) -> Result<(), Box<dyn Error + Send + Sync>> {
        let exposed = !self.server.host.is_loopback();
        if exposed && self.access_token.is_none() && !self.allow_unauthenticated {
            return Err(format!(
                "refusing to start: binding {host} (non-loopback) with no `access_token` and \
                 `allow_unauthenticated` unset. /execute runs caller-supplied code with \
                 caller-supplied credentials, so an unauthenticated reachable port is a full \
                 compromise. Set a token (`access_token` in config, or `RUNLET_ACCESS_TOKEN=<secret>` \
                 in the environment), bind loopback, or opt out with `allow_unauthenticated: true` \
                 (or `RUNLET_ALLOW_UNAUTHENTICATED=1`) if auth is terminated upstream.",
                host = self.server.host,
            )
            .into());
        }
        self.check_ssrf_relaxation(exposed)?;
        Ok(())
    }

    /// SSRF escape-hatch guard (D5): the private-IP relaxation (`debug`) and the wildcard `*`
    /// host allowlist (`engine.allow_wildcard_hosts`) each collapse the host layer down to the
    /// IP classifier alone, making it the *sole* remaining SSRF defense. Refuse to start with
    /// either active on a non-loopback bind unless network isolation is asserted
    /// (`assert_network_isolation`), so "prod accidentally shipped with the guard relaxed" is a
    /// startup failure rather than a silent exposure. Loopback binds (local dev)
    /// and infra-firewalled deployments that assert isolation are unaffected.
    ///
    /// # Errors
    ///
    /// Returns an error when a relaxation is active, the bind is exposed, and isolation is not
    /// asserted.
    fn check_ssrf_relaxation(&self, exposed: bool) -> Result<(), Box<dyn Error + Send + Sync>> {
        let relaxed = self.debug || self.engine.allow_wildcard_hosts;
        if relaxed && exposed && !self.assert_network_isolation {
            let which = if self.debug {
                "`debug` (relaxes the private-IP SSRF block)"
            } else {
                "`engine.allow_wildcard_hosts` (permits a `*` host allowlist)"
            };
            return Err(format!(
                "refusing to start: {which} is active on {host} (non-loopback) but \
                 `assert_network_isolation` is unset. That relaxation leaves the IP \
                 classifier as the sole SSRF defense, so the bind must be reachable only through \
                 the gateway (enforce with a NetworkPolicy). Bind loopback, drop the \
                 relaxation, or set `assert_network_isolation: true` once egress is \
                 firewalled at the infra layer.",
                host = self.server.host,
            )
            .into());
        }
        Ok(())
    }

    /// Loads config from a file path. Returns defaults if the file doesn't exist.
    ///
    /// # Errors
    ///
    /// Returns an error if the file exists but cannot be read or parsed, if it carries a removed
    /// section (see [`reject_removed_sections`]), or if the resolved limits violate the parse-headroom invariant (see [`EngineConfig::resolve_limits`]).
    ///
    /// [`EngineConfig::resolve_limits`]: runlet_core::config::EngineConfig::resolve_limits
    pub(crate) fn load(path: &Path) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let mut config = if path.exists() {
            let contents = fs::read_to_string(path)?;
            let raw: Map<String, Value> = serde_json::from_str(&contents)?;
            reject_removed_sections(&raw)?;
            serde_json::from_value::<Self>(Value::Object(raw))?
        } else {
            Self::default()
        };
        config.apply_env_overrides();
        config.engine.resolve_limits()?;
        config.resolve_currencies()?;
        Ok(config)
    }

    /// Resolves the operator `currencies` policy into [`Config::currency_table`] and checks that
    /// `default_currency` (uppercased, as construction does) is in the effective set — the
    /// built-in table when `currencies` is absent.
    fn resolve_currencies(&mut self) -> Result<(), Box<dyn Error + Send + Sync>> {
        self.currency_table = self
            .currencies
            .as_ref()
            .map(CurrencyConfig::resolve)
            .transpose()?;
        if let Some(code) = self.default_currency.as_deref() {
            let upper = code.to_uppercase();
            let known = self.currency_table.as_ref().map_or_else(
                || CurrencyTable::builtin().contains(&upper),
                |table| table.contains(&upper),
            );
            if !known {
                return Err(format!(
                    "default_currency `{upper}` is not in the configured currencies"
                )
                .into());
            }
        }
        Ok(())
    }

    /// Applies environment-variable overrides for the `/execute` auth gate on top of the
    /// file/defaults. A container image never bakes credentials into a config file, so the two
    /// knobs an operator most needs at `docker run` time are injectable via the environment:
    /// `RUNLET_ACCESS_TOKEN` sets the bearer token (a non-empty value wins over the file), and a
    /// truthy `RUNLET_ALLOW_UNAUTHENTICATED` opts a non-loopback bind out of the token requirement
    /// (auth terminated upstream / a local quickstart). Env wins over the file so the same image
    /// can be pointed either way without editing a mounted config. Reads the env once here and
    /// delegates the (unsafe-free, testable) merge to [`Self::apply_auth_overrides`].
    fn apply_env_overrides(&mut self) {
        let token = env::var("RUNLET_ACCESS_TOKEN").ok();
        let allow = env::var("RUNLET_ALLOW_UNAUTHENTICATED").ok();
        self.apply_auth_overrides(token, allow.as_deref());
    }

    /// Pure merge of the auth-gate env overrides, split out so it is unit-testable without
    /// mutating process env (`std::env::set_var` is `unsafe` in edition 2024, which this crate
    /// forbids). A non-empty `access_token` replaces the configured token; a truthy
    /// `allow_unauthenticated` sets the opt-out (it never *clears* a config-set opt-out).
    pub(super) fn apply_auth_overrides(
        &mut self,
        access_token: Option<String>,
        allow_unauthenticated: Option<&str>,
    ) {
        if let Some(token) = access_token
            && !token.is_empty()
        {
            self.access_token = Some(token);
        }
        if allow_unauthenticated.is_some_and(is_truthy) {
            self.allow_unauthenticated = true;
        }
    }
}
