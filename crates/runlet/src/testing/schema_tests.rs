//! Keeps `container/test-file.schema.json` and the shipped example in step with the loader.
//!
//! The loader's serde structs are the single source of truth: each denies unknown fields, so
//! feeding one a probe key makes serde list every field it accepts, and that list is compared with
//! the schema. Adding a field to a struct without the schema (or vice versa) fails here.

use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::file::{Case, Expect, Fixture, FixtureRequest, FixtureResponse, TestFile, discover};

const SCHEMA: &str = include_str!("../../../../container/test-file.schema.json");

/// The JSON field names `T` accepts, read from serde's unknown-field error.
///
/// serde reports ``unknown field `__probe`, expected one of `a`, `b`, …`` (or ``expected `a` or
/// `b```, or ``expected `a```), so every backtick-quoted name after `expected` is a field.
fn loader_fields<T: DeserializeOwned>() -> Vec<String> {
    let Err(err) = serde_json::from_str::<T>(r#"{"__probe": 0}"#) else {
        panic!("probe key was accepted: struct must deny unknown fields");
    };
    let message = err.to_string();
    let (_, expected) = message
        .split_once("expected")
        .unwrap_or_else(|| panic!("unexpected serde error shape: {message}"));
    let fields: Vec<String> = expected
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect();
    assert!(!fields.is_empty(), "no fields parsed from: {message}");
    fields
}

/// Compares the property names of the schema object at `path` with what `T` accepts.
fn assert_schema_matches<T: DeserializeOwned>(path: &[&str]) {
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    let mut node = &schema;
    for step in path {
        node = &node[*step];
    }
    let def = path.join("/");
    let properties = node
        .as_object()
        .unwrap_or_else(|| panic!("schema {def} missing"));
    let mut in_schema: Vec<&str> = properties.keys().map(String::as_str).collect();
    let mut in_loader = loader_fields::<T>();
    in_schema.sort_unstable();
    in_loader.sort_unstable();
    assert_eq!(in_schema, in_loader, "schema {def} drifted from the loader");
}

#[test]
fn schema_root_fields_match_loader() {
    assert_schema_matches::<TestFile>(&["properties"]);
}

#[test]
fn schema_case_fields_match_loader() {
    assert_schema_matches::<Case>(&["$defs", "case", "properties"]);
}

#[test]
fn schema_expect_fixture_request_response_fields_match_loader() {
    assert_schema_matches::<Expect>(&["$defs", "expect", "properties"]);
    assert_schema_matches::<Fixture>(&["$defs", "fixture", "properties"]);
    assert_schema_matches::<FixtureRequest>(&["$defs", "request", "properties"]);
    assert_schema_matches::<FixtureResponse>(&[
        "$defs",
        "fixture",
        "properties",
        "response",
        "properties",
    ]);
}

#[test]
fn loader_fields_parses_every_serde_shape() {
    // Many fields ("expected one of …") and the serde-renamed keys come through as JSON names.
    let mut root = loader_fields::<TestFile>();
    root.sort_unstable();
    assert_eq!(root, ["$schema", "cases"]);
    let case = loader_fields::<Case>();
    assert!(case.iter().any(|field| field == "match"));
}

#[test]
fn example_project_loads() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/pricing-tests/tests");
    let files = discover(&dir, &[]).unwrap();
    assert!(!files.is_empty());
    assert!(files.iter().all(|file| file.cases.len() >= 3));
}
