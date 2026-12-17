//! `runlet run`: execute one script in-process and print its envelope.
//!
//! Deliberately starts no tokio runtime: the real HTTP transport uses `reqwest::blocking`, which
//! panics inside one.

use std::error::Error;
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use runlet_core::host::{ExecMetrics, Outcome};
use runlet_core::sys::SysConfig;
use runlet_core::{CapabilitySet, ExecOutcome, Invocation};
use serde_json::Value;

use super::RunArgs;
use super::envelope::{outcome_failed, outcome_json};
use crate::boot::{Booted, boot};

/// Boxed error type shared by the CLI entry points.
type BoxError = Box<dyn Error + Send + Sync>;

/// Reads and parses a `--sys` JSON file (`{env, secrets}`).
///
/// # Errors
///
/// Returns an error if the file cannot be read or is not a valid `sys` document.
pub(crate) fn load_sys(path: &Path) -> Result<SysConfig, BoxError> {
    let text = fs::read_to_string(path)
        .map_err(|err| format!("cannot read sys file {}: {err}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|err| format!("invalid sys file {}: {err}", path.display()).into())
}

/// Reads the context JSON text (`-` = stdin, none = `{}`) and checks it is a JSON object.
fn read_context(source: Option<&str>) -> Result<String, BoxError> {
    let text = match source {
        None => return Ok("{}".to_owned()),
        Some("-") => {
            let mut buffer = String::new();
            let _read = io::stdin()
                .read_to_string(&mut buffer)
                .map_err(|err| format!("cannot read context from stdin: {err}"))?;
            buffer
        }
        Some(path) => fs::read_to_string(path)
            .map_err(|err| format!("cannot read context file {path}: {err}"))?,
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(_)) => Ok(text),
        Ok(_) => Err("context must be a JSON object".into()),
        Err(err) => Err(format!("context is not valid JSON: {err}").into()),
    }
}

/// Runs `invocation` on the booted host (synchronously, no tokio runtime) and returns the CLI
/// envelope. A pre-execution failure (unknown key, shutting down) is an `Err` from the host; it
/// becomes the same envelope shape as an in-execution engine error.
pub(crate) fn execute(booted: &Booted, invocation: Invocation<'_>) -> Value {
    let started = Instant::now();
    let outcome = booted.host.run(invocation).unwrap_or_else(|err| Outcome {
        result: ExecOutcome::Error(err),
        effects: Vec::new(),
        logs: Vec::new(),
        metrics: ExecMetrics::default(),
    });
    outcome_json(
        outcome,
        started.elapsed().as_micros(),
        booted.config.error_debug,
        booted.config.timeout_retryable,
    )
}

/// A target ending in `.js` / `.mjs` is a script file; anything else is a registry key.
fn is_file_target(target: &str) -> bool {
    Path::new(target)
        .extension()
        .is_some_and(|ext| ext == "js" || ext == "mjs")
}

/// Runs the script named by `args`, writes the pretty-printed envelope to `out`, and returns the
/// exit code: `0` when `error` is null, `1` when the envelope carries an error.
///
/// # Errors
///
/// Returns an error (the caller exits `2`) for config-load failures, unreadable context / sys /
/// script files, a non-object context, or a failure writing the result.
pub(crate) fn run_command(args: &RunArgs, out: &mut dyn Write) -> Result<ExitCode, BoxError> {
    let context = read_context(args.context.as_deref())?;
    let sys = args.sys.as_deref().map(load_sys).transpose()?;
    let source = if is_file_target(&args.target) {
        Some(
            fs::read_to_string(&args.target)
                .map_err(|err| format!("cannot read script {}: {err}", args.target))?,
        )
    } else {
        None
    };
    let booted = boot(&args.config)?;

    let caps = CapabilitySet {
        allowed_hosts: &args.allow_hosts,
        sys: sys.as_ref(),
        io: &[],
    };
    let mut invocation = source
        .as_deref()
        .map_or_else(
            || Invocation::registered(&args.target, &context),
            |code| Invocation::inline(code, &context),
        )
        .profile(args.profile)
        .caps(caps);
    if let Some(currency) = booted.config.default_currency.as_deref() {
        invocation = invocation.default_currency(currency);
    }

    let envelope = execute(&booted, invocation);

    serde_json::to_writer_pretty(&mut *out, &envelope)?;
    writeln!(out)?;
    Ok(if outcome_failed(&envelope) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}
