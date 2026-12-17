//! `runlet test`: the JSON test-file format, loading and discovery.

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the runlet test runner (later task)")
)]
pub(crate) mod assert;
#[expect(dead_code, reason = "consumed by the runlet test runner (later task)")]
pub(crate) mod file;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the runlet test runner (later task)")
)]
pub(crate) mod fixtures;

#[cfg(test)]
mod assert_tests;
#[cfg(test)]
mod file_tests;
#[cfg(test)]
mod fixtures_tests;
