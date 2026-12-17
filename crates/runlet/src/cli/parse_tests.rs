//! Argument-parsing tests.

use std::path::PathBuf;

use runlet_core::Profile;

use super::{Command, RunArgs, TestArgs, UsageError, parse_args};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|item| (*item).to_owned()).collect()
}

#[test]
fn no_args_serves_default_config() {
    assert_eq!(
        parse_args(&[]),
        Ok(Command::Serve {
            config: PathBuf::from("config.json")
        })
    );
}

#[test]
fn help_flag_and_word() {
    assert_eq!(parse_args(&args(&["--help"])), Ok(Command::Help));
    assert_eq!(parse_args(&args(&["help"])), Ok(Command::Help));
}

#[test]
fn run_defaults() {
    assert_eq!(
        parse_args(&args(&["run", "a.js"])),
        Ok(Command::Run(RunArgs {
            target: "a.js".to_owned(),
            context: None,
            profile: Profile::Full,
            allow_hosts: Vec::new(),
            sys: None,
            config: PathBuf::from("config.json"),
        }))
    );
}

#[test]
fn run_with_options() {
    let parsed = parse_args(&args(&[
        "run",
        "billing/invoice",
        "--context",
        "-",
        "--profile",
        "deterministic",
        "--allow-host",
        "a",
        "--allow-host",
        "b",
    ]));
    assert_eq!(
        parsed,
        Ok(Command::Run(RunArgs {
            target: "billing/invoice".to_owned(),
            context: Some("-".to_owned()),
            profile: Profile::Deterministic,
            allow_hosts: vec!["a".to_owned(), "b".to_owned()],
            sys: None,
            config: PathBuf::from("config.json"),
        }))
    );
}

#[test]
fn test_with_options() {
    let parsed = parse_args(&args(&[
        "test", "billing", "acme/x", "--live", "-v", "--sys", "s.json", "--config", "c.json",
    ]));
    assert_eq!(
        parsed,
        Ok(Command::Test(TestArgs {
            prefixes: vec!["billing".to_owned(), "acme/x".to_owned()],
            live: true,
            sys: Some(PathBuf::from("s.json")),
            config: PathBuf::from("c.json"),
            verbose: true,
        }))
    );
}

#[test]
fn run_missing_target_is_usage_error() {
    assert!(matches!(parse_args(&args(&["run"])), Err(UsageError(_))));
}

#[test]
fn run_bad_profile_is_usage_error() {
    assert!(matches!(
        parse_args(&args(&["run", "a.js", "--profile", "fast"])),
        Err(UsageError(_))
    ));
}

#[test]
fn test_unknown_flag_is_usage_error() {
    assert!(matches!(
        parse_args(&args(&["test", "--bogus"])),
        Err(UsageError(_))
    ));
}

#[test]
fn unknown_command_is_usage_error() {
    assert!(matches!(parse_args(&args(&["deploy"])), Err(UsageError(_))));
}
