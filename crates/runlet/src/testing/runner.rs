//! `runlet test`: runs each discovered case in-process (fixture transport unless `--live`),
//! checks its expectations and reports.
//!
//! Like `run`, starts no tokio runtime: the real HTTP transport (live cases) uses
//! `reqwest::blocking`, which panics inside one.

use std::error::Error;
use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;

use runlet_core::sys::SysConfig;
use runlet_core::{CapabilitySet, HttpTransport, Invocation, Profile};
use serde_json::Value;

use super::assert::{Mismatch, check_case};
use super::file::{Case, CaseProfile, FileError, LoadedFile, discover};
use super::fixtures::FixtureTransport;
use super::report::render;
use crate::boot::{Booted, boot};
use crate::cli::TestArgs;
use crate::cli::run::{execute, load_sys};

/// Boxed error type shared by the CLI entry points.
type BoxError = Box<dyn Error + Send + Sync>;

/// How a case ended.
#[derive(Debug)]
pub(crate) enum CaseStatus {
    /// Every expectation held.
    Pass,
    /// At least one expectation failed.
    Fail(Vec<Mismatch>),
    /// A `live` case run without `--live`.
    Skipped,
}

/// One case's result.
#[derive(Debug)]
pub(crate) struct CaseResult {
    /// The test file's (= script's) key.
    pub(crate) key: String,
    /// The case name.
    pub(crate) name: String,
    /// Pass / fail / skip.
    pub(crate) status: CaseStatus,
    /// The execution envelope (`null` when skipped).
    pub(crate) envelope: Value,
}

/// Maps a test-file profile to the engine profile.
const fn engine_profile(profile: CaseProfile) -> Profile {
    match profile {
        CaseProfile::Deterministic => Profile::Deterministic,
        CaseProfile::Full => Profile::Full,
    }
}

/// Runs one case of the script `key`.
///
/// Non-live cases always get a [`FixtureTransport`] (even with no fixtures), so nothing reaches
/// the network; a `live` case uses the real transport when `live` is set and is skipped
/// otherwise.
pub(crate) fn run_case(
    booted: &Booted,
    key: &str,
    case: &Case,
    sys: Option<&SysConfig>,
    live: bool,
) -> CaseResult {
    let result = |status, envelope| CaseResult {
        key: key.to_owned(),
        name: case.name.clone(),
        status,
        envelope,
    };
    if case.live && !live {
        return result(CaseStatus::Skipped, Value::Null);
    }

    // A `Map<String, Value>` always serializes; `{}` is the same empty context as `run`'s.
    let context = serde_json::to_string(&case.context).unwrap_or_else(|_| "{}".to_owned());
    let caps = CapabilitySet {
        allowed_hosts: &case.allowed_hosts,
        sys,
        io: &[],
    };
    let mut invocation = Invocation::registered(key, &context)
        .profile(engine_profile(case.profile))
        .caps(caps);
    if let Some(currency) = case
        .currency
        .as_deref()
        .or(booted.config.default_currency.as_deref())
    {
        invocation = invocation.default_currency(currency);
    }
    let transport = (!case.live).then(|| Arc::new(FixtureTransport::new(case.http.clone())));
    if let Some(fixtures) = &transport {
        let shared: Arc<dyn HttpTransport> = Arc::<FixtureTransport>::clone(fixtures);
        invocation = invocation.http_transport(shared);
    }

    let envelope = execute(booted, invocation);
    let report = transport.as_deref().map(FixtureTransport::finish);
    let mismatches = check_case(&case.expect, case.r#match, &envelope, report.as_ref());
    let status = if mismatches.is_empty() {
        CaseStatus::Pass
    } else {
        CaseStatus::Fail(mismatches)
    };
    result(status, envelope)
}

/// Every test file must test a registered script; checked before anything runs.
fn check_keys(booted: &Booted, files: &[LoadedFile]) -> Result<(), FileError> {
    files
        .iter()
        .find(|file| booted.registry.get(&file.key).is_none())
        .map_or(Ok(()), |file| {
            Err(FileError {
                path: file.path.clone(),
                message: format!("no registered script with key `{}`", file.key),
            })
        })
}

/// Runs `runlet test`: discovers the selected test files, runs every case, writes the report to
/// `out`, and returns `0` when nothing failed (skips are fine) or `1` otherwise.
///
/// # Errors
///
/// Returns an error (the caller exits `2`) for an unreadable `--sys` file, a config/boot failure,
/// an invalid test file, a test file whose key has no registered script, or a failure writing
/// the report.
pub(crate) fn test_command(args: &TestArgs, out: &mut dyn Write) -> Result<ExitCode, BoxError> {
    let sys = args.sys.as_deref().map(load_sys).transpose()?;
    let booted = boot(&args.config)?;
    let files =
        discover(&booted.config.tests_dir, &args.prefixes).map_err(|err| err.to_string())?;
    check_keys(&booted, &files).map_err(|err| err.to_string())?;

    let results: Vec<CaseResult> = files
        .iter()
        .flat_map(|file| {
            file.cases
                .iter()
                .map(|case| run_case(&booted, &file.key, case, sys.as_ref(), args.live))
        })
        .collect();
    render(&results, args.verbose, out)?;
    let failed = results
        .iter()
        .any(|result| matches!(result.status, CaseStatus::Fail(_)));
    Ok(if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}
