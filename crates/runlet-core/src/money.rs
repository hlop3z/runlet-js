//! Currency-bound money helper for the `QuickJS` sandbox (`$std.money`, mirrored to the `$` global).
//!
//! `$(amount, currency?)` builds a currency-bound value that is safe by construction (same-currency
//! arithmetic, no implicit FX, per-currency minor units). It is pure JS composed over the
//! `__decimal` FFI and the ISO 4217 exponent table (`js/iso4217.json`, see [`crate::currency`]) — no Rust FFI of its own — so it is
//! always injected, right after `$std.decimal`.
//!
//! Two data cross from Rust. The resolved **default currency** (`config.currency` else the operator
//! `default_currency`) is set as `globalThis.__default_currency` for the construction cascade to
//! fall back on; `None`/empty leaves it unset, so a currency-less `$("19.99")` throws a
//! plain-language error. The effective **currency table** (operator table, else the ISO 4217
//! defaults) is a getter-only, non-configurable `__currency_table` global installed before any user
//! code runs; its first read builds the table natively ([`register_currency_table`]).

#[cfg(test)]
use rquickjs::Value as JsValue;
use rquickjs::object::Property;
use rquickjs::{Ctx, Exception, Function, Object, Persistent};
use std::error::Error;

use crate::currency::CurrencyTable;

/// JS wrapper — `src/js/money.js` (a function body) wrapped as an IIFE at compile time. Depends on
/// `Decimal` already being injected (it reads `$std.decimal`) and on `__currency_table` being
/// readable ([`register_currency_table`]).
pub(crate) const MONEY_WRAPPER: &str =
    concat!("(function () {\n", include_str!("js/money.js"), "\n})();");

/// Builds the effective currency table (`table` JSON, else the bundled ISO 4217 defaults) as a
/// frozen **null-prototype** object. Built natively (no JS-level `JSON.parse`): with no prototype,
/// `Object.prototype` pollution adds no codes, and `money.js` checks membership with the
/// (non-overridable) `in` operator.
fn build_currency_table<'js>(
    qctx: &Ctx<'js>,
    table: Option<&str>,
) -> Result<Object<'js>, Box<dyn Error + Send + Sync>> {
    let json = table.map_or_else(|| CurrencyTable::builtin().to_json(), str::to_owned);
    let parsed = qctx
        .json_parse(json)?
        .into_object()
        .ok_or("currency table must be a JSON object")?;
    let object = Object::new(qctx.clone())?;
    object.set_prototype(None)?;
    for prop in parsed.props::<String, rquickjs::Value<'_>>() {
        let (code, exponent) = prop?;
        object.set(code, exponent)?;
    }
    let object_ctor: Object<'_> = qctx.globals().get("Object")?;
    let freeze: Function<'_> = object_ctor.get("freeze")?;
    let _frozen: rquickjs::Value<'_> = freeze.call((object.clone(),))?;
    Ok(object)
}

/// Registers the native `__currencyBuild()` behind the lazy `__currency_table` accessor that
/// `js/std_lazy.js` installs before any user code runs. Building the table costs ~150µs (parse,
/// copy, freeze), so it is paid only by a request that actually reads it, once (the accessor
/// memoizes). The native is a non-writable, non-configurable global, so a script can neither swap
/// nor shadow it; calling it directly just yields another genuine table.
///
/// # Errors
///
/// Returns an error if registering the native fails.
pub(crate) fn register_currency_table(
    qctx: &Ctx<'_>,
    table: Option<&str>,
) -> Result<(), rquickjs::Error> {
    let owned = table.map(str::to_owned);
    let build = Function::new(
        qctx.clone(),
        move |bctx: Ctx<'_>| -> rquickjs::Result<Persistent<Object<'static>>> {
            let object = build_currency_table(&bctx, owned.as_deref())
                .map_err(|err| Exception::throw_message(&bctx, &err.to_string()))?;
            Ok(Persistent::save(&bctx, object))
        },
    )?
    .with_name("__currencyBuild")?;
    qctx.globals()
        .prop("__currencyBuild", Property::from(build))?;
    Ok(())
}

/// Defines `globalThis.__currency_table` eagerly as the frozen table on a non-writable,
/// non-configurable global — the crate's unit-test harness path; the engine goes through
/// [`register_currency_table`] and the lazy accessor instead.
///
/// # Errors
///
/// Returns an error if the JSON does not parse to an object or a JS call fails.
#[cfg(test)]
fn define_currency_table(
    qctx: &Ctx<'_>,
    table: Option<&str>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let object = build_currency_table(qctx, table)?;
    qctx.globals()
        .prop("__currency_table", Property::from(object))?;
    Ok(())
}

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
    define_currency_table(qctx, None)?;
    let wrapper: JsValue<'_> = qctx.eval(MONEY_WRAPPER)?;
    drop(wrapper);
    Ok(())
}
