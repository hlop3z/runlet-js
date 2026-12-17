//! Command-line surface: `runlet` (serve), `runlet run`, `runlet test`.
//!
//! Hand-written argument parsing (no `clap`): the grammar is tiny and the workspace keeps its
//! dependency set closed.

use std::path::PathBuf;
use std::slice::Iter;

use runlet_core::Profile;

pub(crate) mod envelope;
pub(crate) mod run;

/// Default config path shared by every subcommand.
const DEFAULT_CONFIG: &str = "config.json";

/// Usage text printed on `--help` and after a [`UsageError`].
pub(crate) const USAGE: &str = "\
usage:
  runlet [serve [--config <file>]]       start the HTTP server (default: config.json)
  runlet run <script|key> [options]      run one script and print its result
      --context <file|->                 JSON context (a path, or `-` for stdin)
      --profile <full|deterministic>     engine profile (default: full)
      --allow-host <host>                allow an outbound HTTP host (repeatable)
      --sys <file>                       JSON `sys` value (secrets live here)
      --config <file>                    server config (default: config.json)
  runlet test [prefix...] [options]      run script test cases
      --live                             also run `live: true` cases against the real network
      --sys <file>                       JSON `sys` value (secrets live here)
      --config <file>                    server config (default: config.json)
      -v, --verbose                      print each case's full envelope (passing cases always print)
  runlet help | --help                   show this text
";

/// A parsed invocation.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    /// Start the HTTP server.
    Serve {
        /// Path of the server config file.
        config: PathBuf,
    },
    /// Run one script.
    Run(RunArgs),
    /// Run script test cases.
    Test(TestArgs),
    /// Print usage and exit successfully.
    Help,
}

/// Arguments of `runlet run`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RunArgs {
    /// Script file path or registry key.
    pub(crate) target: String,
    /// Context source: a file path, or `-` for stdin.
    pub(crate) context: Option<String>,
    /// Engine profile.
    pub(crate) profile: Profile,
    /// Hosts the script may reach over HTTP.
    pub(crate) allow_hosts: Vec<String>,
    /// Optional `sys` JSON file.
    pub(crate) sys: Option<PathBuf>,
    /// Server config path (registries, engine limits).
    pub(crate) config: PathBuf,
}

/// Arguments of `runlet test`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TestArgs {
    /// Key prefixes selecting which scripts' tests run (empty = all).
    pub(crate) prefixes: Vec<String>,
    /// Use the real network instead of fixtures.
    pub(crate) live: bool,
    /// Optional `sys` JSON file.
    pub(crate) sys: Option<PathBuf>,
    /// Server config path.
    pub(crate) config: PathBuf,
    /// Print passing cases too.
    pub(crate) verbose: bool,
}

/// A command-line mistake; the message is shown before the usage text.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct UsageError(pub(crate) String);

/// Fetches the value of `flag` from the iterator.
fn value_of(flag: &str, rest: &mut Iter<'_, String>) -> Result<String, UsageError> {
    rest.next()
        .cloned()
        .ok_or_else(|| UsageError(format!("{flag} requires a value")))
}

/// Parses an engine profile name.
fn parse_profile(name: &str) -> Result<Profile, UsageError> {
    match name {
        "full" => Ok(Profile::Full),
        "deterministic" => Ok(Profile::Deterministic),
        other => Err(UsageError(format!(
            "unknown profile `{other}` (expected `full` or `deterministic`)"
        ))),
    }
}

/// Parses the arguments after `run`.
fn parse_run(mut rest: Iter<'_, String>) -> Result<Command, UsageError> {
    let mut target: Option<String> = None;
    let mut run = RunArgs {
        target: String::new(),
        context: None,
        profile: Profile::Full,
        allow_hosts: Vec::new(),
        sys: None,
        config: PathBuf::from(DEFAULT_CONFIG),
    };
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--context" => run.context = Some(value_of(arg, &mut rest)?),
            "--profile" => run.profile = parse_profile(&value_of(arg, &mut rest)?)?,
            "--allow-host" => run.allow_hosts.push(value_of(arg, &mut rest)?),
            "--sys" => run.sys = Some(PathBuf::from(value_of(arg, &mut rest)?)),
            "--config" => run.config = PathBuf::from(value_of(arg, &mut rest)?),
            // A lone `-` is a value-like positional, not a flag.
            flag if flag.starts_with('-') && flag != "-" => {
                return Err(UsageError(format!("unknown option `{flag}` for `run`")));
            }
            positional => {
                if target.replace(positional.to_owned()).is_some() {
                    return Err(UsageError("`run` takes exactly one script".to_owned()));
                }
            }
        }
    }
    run.target =
        target.ok_or_else(|| UsageError("`run` requires a script path or key".to_owned()))?;
    Ok(Command::Run(run))
}

/// Parses the arguments after `test`.
fn parse_test(mut rest: Iter<'_, String>) -> Result<Command, UsageError> {
    let mut test = TestArgs {
        prefixes: Vec::new(),
        live: false,
        sys: None,
        config: PathBuf::from(DEFAULT_CONFIG),
        verbose: false,
    };
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--live" => test.live = true,
            "-v" | "--verbose" => test.verbose = true,
            "--sys" => test.sys = Some(PathBuf::from(value_of(arg, &mut rest)?)),
            "--config" => test.config = PathBuf::from(value_of(arg, &mut rest)?),
            flag if flag.starts_with('-') => {
                return Err(UsageError(format!("unknown option `{flag}` for `test`")));
            }
            prefix => test.prefixes.push(prefix.to_owned()),
        }
    }
    Ok(Command::Test(test))
}

/// Parses the arguments after `serve`.
fn parse_serve(mut rest: Iter<'_, String>) -> Result<Command, UsageError> {
    let mut config = PathBuf::from(DEFAULT_CONFIG);
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--config" => config = PathBuf::from(value_of(arg, &mut rest)?),
            other => {
                return Err(UsageError(format!(
                    "unknown argument `{other}` for `serve`"
                )));
            }
        }
    }
    Ok(Command::Serve { config })
}

/// Parses the process arguments (`argv[0]` excluded) into a [`Command`].
///
/// # Errors
///
/// Returns a [`UsageError`] for an unknown subcommand or option, a missing value, or a missing
/// required argument.
pub(crate) fn parse_args(args: &[String]) -> Result<Command, UsageError> {
    let mut iter = args.iter();
    match iter.next().map(String::as_str) {
        None => Ok(Command::Serve {
            config: PathBuf::from(DEFAULT_CONFIG),
        }),
        Some("--help" | "-h" | "help") => Ok(Command::Help),
        Some("serve") => parse_serve(iter),
        Some("run") => parse_run(iter),
        Some("test") => parse_test(iter),
        Some(other) => Err(UsageError(format!("unknown command `{other}`"))),
    }
}

#[cfg(test)]
mod envelope_tests;
#[cfg(test)]
mod parse_tests;
#[cfg(test)]
mod run_tests;
