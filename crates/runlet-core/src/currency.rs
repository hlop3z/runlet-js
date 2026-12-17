//! ISO 4217 currency table: code -> minor-unit exponent.
//!
//! The built-in defaults live in a single source, `js/iso4217.json`, which is both parsed here
//! and spliced into the `money.js` wrapper at compile time, so Rust and JS can never drift.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

/// Compiled-in ISO 4217 defaults (`{"USD":2,...}`).
const BUILTIN_JSON: &str = include_str!("js/iso4217.json");

/// Parsed once on first use.
static BUILTIN: LazyLock<CurrencyTable> = LazyLock::new(|| CurrencyTable {
    exponents: serde_json::from_str(BUILTIN_JSON)
        .unwrap_or_else(|_err| unreachable!("iso4217.json is valid and checked by tests")),
});

/// A set of currency codes with their minor-unit exponents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrencyTable {
    /// Code to exponent, ordered for stable JSON output.
    exponents: BTreeMap<String, u8>,
}

impl CurrencyTable {
    /// The compiled-in ISO 4217 table.
    #[must_use]
    pub fn builtin() -> Self {
        BUILTIN.clone()
    }

    /// Whether `code` is in the table.
    #[must_use]
    pub fn contains(&self, code: &str) -> bool {
        self.exponents.contains_key(code)
    }

    /// The minor-unit exponent of `code`, if known.
    #[must_use]
    pub fn exponent(&self, code: &str) -> Option<u8> {
        self.exponents.get(code).copied()
    }

    /// The table as a JSON object (`{"USD":2,...}`), as consumed by `money.js`.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.exponents).unwrap_or_else(|_err| unreachable!())
    }
}

/// Operator currency policy: extra codes plus an optional allow- or deny-list over the result.
///
/// `allow` and `disable` are mutually exclusive; with neither, the set is the built-ins plus `add`.
#[derive(Deserialize, Default, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct CurrencyConfig {
    /// Codes to add (or override the exponent of), as `{"XTS": 3}`.
    #[serde(default)]
    pub add: BTreeMap<String, u8>,
    /// Keep only these codes.
    pub allow: Option<Vec<String>>,
    /// Remove these codes.
    pub disable: Option<Vec<String>>,
}

/// `^[A-Z]{3}$`.
fn is_code(code: &str) -> bool {
    code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_uppercase())
}

impl CurrencyConfig {
    /// Resolves the policy into the effective [`CurrencyTable`].
    ///
    /// # Errors
    ///
    /// Returns a `currencies: `-prefixed message when the policy is contradictory or malformed
    /// (both `allow` and `disable`, a bad code, an exponent above 4, an empty `allow`, an unknown
    /// code in `allow`/`disable`, or an `add` code that `allow` excludes).
    pub fn resolve(&self) -> Result<CurrencyTable, String> {
        self.resolve_inner()
            .map_err(|msg| format!("currencies: {msg}"))
    }

    /// [`resolve`](Self::resolve) without the message prefix.
    fn resolve_inner(&self) -> Result<CurrencyTable, String> {
        if self.allow.is_some() && self.disable.is_some() {
            return Err("use either `allow` or `disable`, not both".to_owned());
        }
        let listed = self.allow.iter().chain(self.disable.iter()).flatten();
        for code in self.add.keys().chain(listed) {
            if !is_code(code) {
                return Err(format!(
                    "invalid currency code `{code}` (expected three uppercase letters, ISO 4217)"
                ));
            }
        }
        if let Some((code, _)) = self.add.iter().find(|&(_, &exponent)| exponent > 4) {
            return Err(format!("exponent for `{code}` must be 0..=4"));
        }
        if self.allow.as_ref().is_some_and(Vec::is_empty) {
            return Err("`allow` must list at least one currency".to_owned());
        }

        let mut table = CurrencyTable::builtin();
        table.exponents.extend(self.add.clone());

        for (mode, codes) in [("allow", &self.allow), ("disable", &self.disable)] {
            if let Some(code) = codes.iter().flatten().find(|code| !table.contains(code)) {
                return Err(format!("unknown currency `{code}` in `{mode}`"));
            }
        }
        if let Some(disable) = &self.disable
            && let Some(code) = self.add.keys().find(|code| disable.contains(code))
        {
            return Err(format!("`{code}` is in both `add` and `disable`"));
        }
        if let Some(allow) = &self.allow {
            if let Some(code) = self.add.keys().find(|code| !allow.contains(code)) {
                return Err(format!("`{code}` is in `add` but not in `allow`"));
            }
            table.exponents.retain(|code, _| allow.contains(code));
        }
        if let Some(disable) = &self.disable {
            table.exponents.retain(|code, _| !disable.contains(code));
        }
        Ok(table)
    }
}

#[cfg(test)]
mod tests {
    use super::{CurrencyConfig, CurrencyTable};
    use std::collections::BTreeMap;

    #[test]
    fn builtin_has_expected_exponents() {
        let t = CurrencyTable::builtin();
        assert_eq!(t.exponent("USD"), Some(2));
        assert_eq!(t.exponent("JPY"), Some(0));
        assert_eq!(t.exponent("BHD"), Some(3));
        assert_eq!(t.exponent("CLF"), Some(4));
        assert_eq!(t.exponent("XCG"), Some(2));
    }

    #[test]
    fn builtin_drops_withdrawn_codes() {
        let t = CurrencyTable::builtin();
        assert!(!t.contains("BGN"));
        assert!(!t.contains("ANG"));
    }

    #[test]
    fn builtin_json_round_trips() {
        let t = CurrencyTable::builtin();
        let back: BTreeMap<String, u8> =
            serde_json::from_str(&t.to_json()).unwrap_or_else(|_err| unreachable!());
        assert_eq!(back, t.exponents);
    }

    fn cfg(json: &str) -> CurrencyConfig {
        serde_json::from_str(json).unwrap_or_else(|err| unreachable!("test config: {err}"))
    }

    fn err_of(json: &str) -> String {
        cfg(json).resolve().expect_err("expected resolve to fail")
    }

    #[test]
    fn resolve_default_is_builtin() {
        assert_eq!(cfg("{}").resolve(), Ok(CurrencyTable::builtin()));
    }

    #[test]
    fn resolve_rejects_allow_and_disable() {
        assert_eq!(
            err_of(r#"{"allow":["USD"],"disable":["EUR"]}"#),
            "currencies: use either `allow` or `disable`, not both"
        );
    }

    #[test]
    fn resolve_rejects_bad_code() {
        let want =
            "currencies: invalid currency code `usd` (expected three uppercase letters, ISO 4217)";
        assert_eq!(err_of(r#"{"add":{"usd":2}}"#), want);
        assert!(err_of(r#"{"allow":["usd"]}"#).contains("`usd`"));
        assert!(err_of(r#"{"disable":["USDX"]}"#).contains("`USDX`"));
    }

    #[test]
    fn resolve_rejects_big_exponent() {
        assert_eq!(
            err_of(r#"{"add":{"XTS":5}}"#),
            "currencies: exponent for `XTS` must be 0..=4"
        );
    }

    #[test]
    fn resolve_rejects_empty_allow() {
        assert_eq!(
            err_of(r#"{"allow":[]}"#),
            "currencies: `allow` must list at least one currency"
        );
    }

    #[test]
    fn resolve_rejects_unknown_in_allow() {
        assert_eq!(
            err_of(r#"{"allow":["XTS"]}"#),
            "currencies: unknown currency `XTS` in `allow`"
        );
    }

    #[test]
    fn resolve_rejects_unknown_in_disable() {
        assert_eq!(
            err_of(r#"{"disable":["XTS"]}"#),
            "currencies: unknown currency `XTS` in `disable`"
        );
    }

    #[test]
    fn resolve_rejects_add_missing_from_allow() {
        assert_eq!(
            err_of(r#"{"add":{"XTS":3},"allow":["USD"]}"#),
            "currencies: `XTS` is in `add` but not in `allow`"
        );
    }

    #[test]
    fn resolve_rejects_add_and_disable_same_code() {
        assert_eq!(
            err_of(r#"{"add":{"XTS":3},"disable":["XTS"]}"#),
            "currencies: `XTS` is in both `add` and `disable`"
        );
    }

    #[test]
    fn resolve_add_overrides_exponent() {
        let t = cfg(r#"{"add":{"JPY":2,"XTS":3}}"#)
            .resolve()
            .expect("resolves");
        assert_eq!(t.exponent("JPY"), Some(2));
        assert_eq!(t.exponent("XTS"), Some(3));
        assert!(t.contains("USD"));
    }

    #[test]
    fn resolve_allow_keeps_only_listed() {
        let t = cfg(r#"{"add":{"XTS":3},"allow":["USD","XTS"]}"#)
            .resolve()
            .expect("resolves");
        assert_eq!(t.to_json(), r#"{"USD":2,"XTS":3}"#);
    }

    #[test]
    fn resolve_disable_removes() {
        let t = cfg(r#"{"disable":["EUR"]}"#).resolve().expect("resolves");
        assert!(!t.contains("EUR"));
        assert!(t.contains("USD"));
    }

    #[test]
    fn serde_rejects_unknown_key() {
        assert!(serde_json::from_str::<CurrencyConfig>(r#"{"remove":[]}"#).is_err());
    }
}
