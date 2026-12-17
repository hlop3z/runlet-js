//! The JSON test-file format (`serde` types), validation and discovery under `tests_dir`.
//!
//! Pure data: nothing here runs a script. A file is `{"cases": [...]}`; every struct denies
//! unknown fields, so a stray `sys` / `config` key (secrets and engine config never live in test
//! files) is a hard error rather than silently ignored.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

/// The JSON field names a [`Case`] accepts (kept in step with the struct by the schema drift test).
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the schema drift test reads it")
)]
pub(crate) const CASE_FIELDS: &[&str] = &[
    "name",
    "context",
    "profile",
    "allowed_hosts",
    "currency",
    "http",
    "live",
    "expect",
    "match",
];

/// The JSON field names an [`Expect`] accepts.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the schema drift test reads it")
)]
pub(crate) const EXPECT_FIELDS: &[&str] = &["data", "error", "effects", "logs", "requests"];

/// The JSON field names a [`Fixture`] accepts.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the schema drift test reads it")
)]
pub(crate) const FIXTURE_FIELDS: &[&str] = &["request", "response", "times"];

/// The JSON field names a [`FixtureRequest`] accepts.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the schema drift test reads it")
)]
pub(crate) const REQUEST_FIELDS: &[&str] = &["method", "url", "body", "headers"];

/// The JSON field names a [`FixtureResponse`] accepts.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only the schema drift test reads it")
)]
pub(crate) const RESPONSE_FIELDS: &[&str] = &["status", "body"];

/// One test file: a list of cases.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TestFile {
    /// Editor schema hint; accepted and ignored.
    #[serde(rename = "$schema", default)]
    _schema: Option<IgnoredAny>,
    /// The cases, in file order.
    pub(crate) cases: Vec<Case>,
}

/// Engine profile a case runs under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CaseProfile {
    /// Fixed clock/randomness so output is reproducible.
    Deterministic,
    /// The full, non-deterministic engine.
    Full,
}

/// How `expect` values are compared with the actual result.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum MatchMode {
    /// Exact equality (default).
    #[default]
    Equal,
    /// Expected is a subset of actual.
    Subset,
}

/// One test case.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Case {
    /// Case name, unique within its file.
    pub(crate) name: String,
    /// The script's `context` input.
    #[serde(default)]
    pub(crate) context: Map<String, Value>,
    /// Engine profile (default deterministic).
    #[serde(default = "deterministic")]
    pub(crate) profile: CaseProfile,
    /// Hosts `$std.http` may reach.
    #[serde(default)]
    pub(crate) allowed_hosts: Vec<String>,
    /// Per-case currency.
    pub(crate) currency: Option<String>,
    /// HTTP fixtures.
    #[serde(default)]
    pub(crate) http: Vec<Fixture>,
    /// Use the real network (forces the full profile; incompatible with fixtures).
    #[serde(default)]
    pub(crate) live: bool,
    /// Expected outcome.
    pub(crate) expect: Expect,
    /// Comparison mode (default equal).
    #[serde(default, rename = "match")]
    pub(crate) r#match: MatchMode,
}

/// Expected outcome; at least one key must be present.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Expect {
    /// Expected `data`; an explicit `null` means "expect JSON null" (`Some(Value::Null)`).
    #[serde(default, deserialize_with = "present")]
    pub(crate) data: Option<Value>,
    /// Expected `error` (an explicit `null` is the same as absent).
    pub(crate) error: Option<Value>,
    /// Expected effects.
    pub(crate) effects: Option<Vec<Value>>,
    /// Expected logs.
    pub(crate) logs: Option<Vec<Value>>,
    /// Expected outgoing requests.
    pub(crate) requests: Option<Vec<Value>>,
}

/// A canned HTTP exchange.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Fixture {
    /// Request matcher.
    pub(crate) request: FixtureRequest,
    /// Response to return.
    pub(crate) response: FixtureResponse,
    /// How many times it may match (default 1).
    #[serde(default = "one")]
    pub(crate) times: u32,
}

/// What a fixture matches.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FixtureRequest {
    /// HTTP method.
    pub(crate) method: String,
    /// Full URL.
    pub(crate) url: String,
    /// Optional body to match; an explicit `null` means "the request had no body".
    #[serde(default, deserialize_with = "present")]
    pub(crate) body: Option<Value>,
    /// Optional headers to match.
    pub(crate) headers: Option<BTreeMap<String, String>>,
}

/// A fixture's canned response.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FixtureResponse {
    /// Status code (default 200).
    #[serde(default = "two_hundred")]
    pub(crate) status: u16,
    /// Response body (default `null`).
    #[serde(default)]
    pub(crate) body: Value,
}

/// Wraps any present value (including `null`) in `Some`, so `"data": null` is distinguishable
/// from an absent key.
fn present<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: Deserializer<'de>,
{
    Value::deserialize(deserializer).map(Some)
}

/// serde default for `Case::profile`.
const fn deterministic() -> CaseProfile {
    CaseProfile::Deterministic
}

/// serde default for `Fixture::times`.
const fn one() -> u32 {
    1
}

/// serde default for `FixtureResponse::status`.
const fn two_hundred() -> u16 {
    200
}

/// A validated test file with its discovery key.
#[derive(Debug)]
pub(crate) struct LoadedFile {
    /// Relative path under `tests_dir`, `/`-joined, no extension.
    pub(crate) key: String,
    /// Path on disk.
    pub(crate) path: PathBuf,
    /// Validated cases.
    pub(crate) cases: Vec<Case>,
}

/// A test-file problem (usage-level, exit 2).
#[derive(Debug)]
pub(crate) struct FileError {
    /// File (or directory) at fault.
    pub(crate) path: PathBuf,
    /// What is wrong.
    pub(crate) message: String,
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.message)
    }
}

/// The `/`-joined key of `file` relative to `tests_dir`, without the `.json` extension.
/// Accepts either path separator in both arguments.
pub(crate) fn key_for(tests_dir: &Path, file: &Path) -> String {
    let normalize = |path: &Path| path.to_string_lossy().replace('\\', "/");
    let file_text = normalize(file);
    let dir_text = normalize(tests_dir);
    let relative = file_text
        .strip_prefix(dir_text.trim_end_matches('/'))
        .unwrap_or(&file_text)
        .trim_start_matches('/');
    relative
        .strip_suffix(".json")
        .unwrap_or(relative)
        .to_owned()
}

/// Walks `tests_dir` for `*.json` files, validates each, and returns those whose key starts with
/// any of `prefixes` (all when empty), sorted by key.
///
/// # Errors
/// The first unreadable directory/file, invalid file or failed validation.
pub(crate) fn discover(
    tests_dir: &Path,
    prefixes: &[String],
) -> Result<Vec<LoadedFile>, FileError> {
    let mut paths = Vec::new();
    walk(tests_dir, &mut paths)?;
    let mut files = Vec::new();
    for path in paths {
        let key = key_for(tests_dir, &path);
        if !prefixes.is_empty() && !prefixes.iter().any(|prefix| key.starts_with(prefix)) {
            continue;
        }
        let cases = load_file(&path)?;
        files.push(LoadedFile { key, path, cases });
    }
    files.sort_by(|left, right| left.key.cmp(&right.key));
    Ok(files)
}

/// Recursively collects `*.json` files under `dir`.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), FileError> {
    let fail = |message: String| FileError {
        path: dir.to_path_buf(),
        message,
    };
    let entries = fs::read_dir(dir).map_err(|err| fail(format!("cannot read directory: {err}")))?;
    for entry in entries {
        let path = entry
            .map_err(|err| fail(format!("cannot read directory: {err}")))?
            .path();
        if path.is_dir() {
            walk(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "json") {
            out.push(path);
        }
    }
    Ok(())
}

/// Reads, parses and validates one file.
fn load_file(path: &Path) -> Result<Vec<Case>, FileError> {
    let fail = |message: String| FileError {
        path: path.to_path_buf(),
        message,
    };
    let text = fs::read_to_string(path).map_err(|err| fail(format!("cannot read file: {err}")))?;
    check_null_arrays(&text).map_err(fail)?;
    let parsed: TestFile =
        serde_json::from_str(&text).map_err(|err| fail(format!("invalid test file: {err}")))?;
    let mut cases = parsed.cases;
    let mut seen = HashSet::new();
    for case in &mut cases {
        validate(case).map_err(|reason| fail(format!("case \"{}\": {reason}", case.name)))?;
        if !seen.insert(case.name.clone()) {
            return Err(fail(format!("duplicate case name \"{}\"", case.name)));
        }
    }
    Ok(cases)
}

/// Per-case validation, plus the `live` => `Full` profile override.
fn validate(case: &mut Case) -> Result<(), String> {
    if case.name.is_empty() {
        return Err("`name` must not be empty".to_owned());
    }
    if !case.http.is_empty() && case.allowed_hosts.is_empty() {
        return Err("fixtures need allowed_hosts to enable $std.http".to_owned());
    }
    if case.live && !case.http.is_empty() {
        return Err("`live: true` cannot be combined with `http` fixtures".to_owned());
    }
    if case.live && case.expect.requests.is_some() {
        return Err("`expect.requests` cannot be used with `live: true`".to_owned());
    }
    let expect = &case.expect;
    if expect.data.is_none()
        && expect.error.is_none()
        && expect.effects.is_none()
        && expect.logs.is_none()
        && expect.requests.is_none()
    {
        return Err("`expect` must have at least one key".to_owned());
    }
    if case.http.iter().any(|fixture| fixture.times == 0) {
        return Err("fixture `times` must be at least 1".to_owned());
    }
    if case.live {
        case.profile = CaseProfile::Full;
    }
    Ok(())
}

/// Rejects an explicit `null` for `expect.effects` / `logs` / `requests` (they must be arrays),
/// naming the case and field. Runs on the raw JSON because the typed parse would read `null` as
/// absent. Malformed JSON is left for the typed parse to report.
fn check_null_arrays(text: &str) -> Result<(), String> {
    let Ok(raw) = serde_json::from_str::<Value>(text) else {
        return Ok(());
    };
    let Some(cases) = raw.get("cases").and_then(Value::as_array) else {
        return Ok(());
    };
    for case in cases {
        let name = case.get("name").and_then(Value::as_str).unwrap_or_default();
        for field in ["effects", "logs", "requests"] {
            if case
                .get("expect")
                .and_then(|expect| expect.get(field))
                .is_some_and(Value::is_null)
            {
                return Err(format!("case \"{name}\": expect.{field} must be an array"));
            }
        }
    }
    Ok(())
}
