//! runlet: A sandboxed JS execution service powered by `QuickJS` (HTTP front for `runlet-core`),
//! plus the `run` / `test` developer commands.

mod boot;
mod cli;
mod config;
mod ct;
mod handler;
mod serve;
mod status;
mod telemetry;
mod testing;

use std::env;
use std::io;
use std::path::Path;
use std::process::ExitCode;

use rustls::crypto::aws_lc_rs;
use tokio::runtime::Builder;

use crate::cli::{Command, RunArgs, TestArgs, USAGE, UsageError};

/// Use `mimalloc` as the global allocator for better small-allocation performance.
/// `QuickJS` benefits significantly (~20-40%) from this via the `rust-alloc` feature.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Prints `text` to stderr (the CLI's diagnostic channel).
#[expect(
    clippy::print_stderr,
    reason = "CLI diagnostics before/outside the structured-log subscriber"
)]
fn eprint_text(text: &str) {
    eprintln!("{text}");
}

/// Prints `text` to stdout (help output).
#[expect(
    clippy::print_stdout,
    reason = "`--help` output is the command's result"
)]
fn print_text(text: &str) {
    println!("{text}");
}

/// Starts the server on a multi-thread runtime (same behaviour as `#[tokio::main]`).
fn run_serve(config: &Path) -> ExitCode {
    let booted = match boot::boot(config) {
        Ok(booted) => booted,
        Err(err) => {
            eprint_text(&format!("Error: {err}"));
            return ExitCode::FAILURE;
        }
    };
    telemetry::init();
    let runtime = match Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprint_text(&format!("Error: {err}"));
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(serve::run(booted)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprint_text(&format!("Error: {err}"));
            ExitCode::FAILURE
        }
    }
}

/// Runs `runlet run`: prints the envelope to stdout; usage/config/input errors exit `2`.
fn run_script(args: &RunArgs) -> ExitCode {
    let mut stdout = io::stdout().lock();
    match cli::run::run_command(args, &mut stdout) {
        Ok(code) => code,
        Err(err) => {
            eprint_text(&format!("Error: {err}"));
            ExitCode::from(2)
        }
    }
}

/// Runs `runlet test`: prints the report to stdout; usage/config/test-file errors exit `2`.
fn run_tests(args: &TestArgs) -> ExitCode {
    let mut stdout = io::stdout().lock();
    match testing::runner::test_command(args, &mut stdout) {
        Ok(code) => code,
        Err(err) => {
            eprint_text(&format!("Error: {err}"));
            ExitCode::from(2)
        }
    }
}

/// Entry point: parse arguments, install the process-wide TLS provider, dispatch.
///
/// `main` is deliberately synchronous: the real HTTP transport uses `reqwest::blocking`, which
/// panics inside a tokio runtime, so `run` / `test` must not run under one. Only `serve` builds
/// a runtime.
fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let command = match cli::parse_args(&args) {
        Ok(command) => command,
        Err(UsageError(message)) => {
            eprint_text(&format!("error: {message}\n\n{USAGE}"));
            return ExitCode::from(2);
        }
    };

    // Install `aws-lc-rs` as the single process-wide rustls provider — reused by every TLS
    // path (the `http` client) so the binary links one crypto stack. `Err` just means a default
    // was already installed; either way we're set.
    if aws_lc_rs::default_provider().install_default().is_err() {
        eprint_text("rustls crypto provider was already installed");
    }

    match command {
        Command::Serve { config } => run_serve(&config),
        Command::Run(run_args) => run_script(&run_args),
        Command::Test(test_args) => run_tests(&test_args),
        Command::Help => {
            print_text(USAGE);
            ExitCode::SUCCESS
        }
    }
}
