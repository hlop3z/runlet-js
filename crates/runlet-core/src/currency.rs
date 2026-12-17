//! ISO 4217 currency table: code -> minor-unit exponent.
//!
//! The built-in defaults live in a single source, `js/iso4217.json`, which is both parsed here
//! and spliced into the `money.js` wrapper at compile time, so Rust and JS can never drift.

use std::collections::BTreeMap;
use std::sync::LazyLock;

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

#[cfg(test)]
mod tests {
    use super::CurrencyTable;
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
}
