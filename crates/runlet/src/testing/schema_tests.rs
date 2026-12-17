//! Keeps `container/test-file.schema.json` and the shipped example in step with the loader.

use std::path::PathBuf;

use serde_json::Value;

use super::file::{CASE_FIELDS, discover};

const SCHEMA: &str = include_str!("../../../../container/test-file.schema.json");

#[test]
fn schema_case_fields_match_loader() {
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    let properties = schema["$defs"]["case"]["properties"].as_object().unwrap();
    let mut in_schema: Vec<&str> = properties.keys().map(String::as_str).collect();
    let mut in_loader: Vec<&str> = CASE_FIELDS.to_vec();
    in_schema.sort_unstable();
    in_loader.sort_unstable();
    assert_eq!(in_schema, in_loader);
}

#[test]
fn example_project_loads() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/pricing-tests/tests");
    let files = discover(&dir, &[]).unwrap();
    assert!(!files.is_empty());
    assert!(files.iter().all(|file| file.cases.len() >= 3));
}
