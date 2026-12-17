//! Keeps `container/test-file.schema.json` and the shipped example in step with the loader.

use std::path::PathBuf;

use serde_json::Value;

use super::file::{
    CASE_FIELDS, EXPECT_FIELDS, FIXTURE_FIELDS, REQUEST_FIELDS, RESPONSE_FIELDS, discover,
};

const SCHEMA: &str = include_str!("../../../../container/test-file.schema.json");

fn assert_def_matches(def: &str, loader: &[&str]) {
    assert_def_matches_at(&[def, "properties"], loader);
}

/// Compares the property names of the schema object at `$defs/<path...>` with `loader`.
fn assert_def_matches_at(path: &[&str], loader: &[&str]) {
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    let mut node = &schema["$defs"];
    for step in path {
        node = &node[*step];
    }
    let def = path.join("/");
    let properties = node
        .as_object()
        .unwrap_or_else(|| panic!("schema $defs/{def} missing"));
    let mut in_schema: Vec<&str> = properties.keys().map(String::as_str).collect();
    let mut in_loader: Vec<&str> = loader.to_vec();
    in_schema.sort_unstable();
    in_loader.sort_unstable();
    assert_eq!(
        in_schema, in_loader,
        "schema def `{def}` drifted from the loader"
    );
}

#[test]
fn schema_case_fields_match_loader() {
    assert_def_matches("case", CASE_FIELDS);
}

#[test]
fn schema_expect_fixture_request_response_fields_match_loader() {
    assert_def_matches("expect", EXPECT_FIELDS);
    assert_def_matches("fixture", FIXTURE_FIELDS);
    assert_def_matches("request", REQUEST_FIELDS);
    assert_def_matches_at(
        &["fixture", "properties", "response", "properties"],
        RESPONSE_FIELDS,
    );
}

#[test]
fn example_project_loads() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/pricing-tests/tests");
    let files = discover(&dir, &[]).unwrap();
    assert!(!files.is_empty());
    assert!(files.iter().all(|file| file.cases.len() >= 3));
}
