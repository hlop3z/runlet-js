//! `runlet test`: the JSON test-file format, fixtures, assertions, the runner and its report.

pub(crate) mod assert;
pub(crate) mod file;
pub(crate) mod fixtures;
pub(crate) mod report;
pub(crate) mod runner;

#[cfg(test)]
mod assert_tests;
#[cfg(test)]
mod file_tests;
#[cfg(test)]
mod fixtures_tests;
#[cfg(test)]
mod runner_tests;
#[cfg(test)]
mod schema_tests;
