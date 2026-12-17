//! `runlet test`: the JSON test-file format, loading and discovery.

#[expect(dead_code, reason = "consumed by the runlet test runner (later task)")]
pub(crate) mod file;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the runlet test runner (later task)")
)]
pub(crate) mod fixtures;

#[cfg(test)]
mod file_tests;
#[cfg(test)]
mod fixtures_tests;
