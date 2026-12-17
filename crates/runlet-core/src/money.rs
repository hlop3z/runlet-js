//! Currency-bound money helper for the `QuickJS` sandbox (`$std.money`, mirrored to the `$` global).
//!
//! `$(amount, currency?)` builds a currency-bound value that is safe by construction (same-currency
//! arithmetic, no implicit FX, per-currency minor units). It is pure JS composed over the
//! `__decimal` FFI and the ISO 4217 exponent table (`js/iso4217.json`, see [`crate::currency`]) — no Rust FFI of its own — so it is
//! always injected, right after `$std.decimal`.
//!
//! The one datum crossing from Rust is the resolved **default currency** (`config.currency` else
//! the operator `default_currency`), set as `globalThis.__default_currency` for the construction
//! cascade to fall back on. `None`/empty leaves the fallback unset, so a currency-less `$("19.99")`
//! throws a plain-language error.

#[cfg(test)]
use rquickjs::{Ctx, Value as JsValue};
#[cfg(test)]
use std::error::Error;

/// JS wrapper — `src/js/money.js` (a function body) called with the compiled-in ISO 4217 defaults
/// from `src/js/iso4217.json`, both spliced at compile time so the table has a single source and is
/// not a script-visible global. Depends on `Decimal` already being injected (it reads
/// `$std.decimal`).
pub(crate) const MONEY_WRAPPER: &str = concat!(
    "(function (ISO4217_DEFAULTS) {\n",
    include_str!("js/money.js"),
    "\n})(",
    include_str!("js/iso4217.json"),
    ");"
);

/// Injects `$std.money` (mirrored to the `$` global). Must run after [`crate::decimal::inject_decimal`].
///
/// Uses the built-in ISO 4217 defaults (no operator table), for the crate's unit-test harness.
///
/// `default_currency` is the resolved cascade fallback (`config.currency` else operator default);
/// `None` leaves `__default_currency` empty so an unspecified-currency construction throws.
///
/// # Errors
///
/// Returns an error if setting the global or JS eval fails.
#[cfg(test)]
pub(crate) fn inject_money(
    qctx: &Ctx<'_>,
    default_currency: Option<&str>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    qctx.globals()
        .set("__default_currency", default_currency.unwrap_or(""))?;
    let wrapper: JsValue<'_> = qctx.eval(MONEY_WRAPPER)?;
    drop(wrapper);
    Ok(())
}
