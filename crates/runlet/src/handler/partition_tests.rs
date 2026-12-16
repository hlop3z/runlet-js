//! The fairness/cache key source: the `X-Partition-Key` header, else the `partition` body field,
//! else the shared default (`None`). The box derives no identity of its own.

use super::{header_partition, resolve_partition};
use axum::http::{HeaderMap, HeaderValue};

/// The header wins over the body field.
#[test]
fn header_takes_precedence_over_body() {
    let key = resolve_partition(Some("hdr".to_owned()), Some("body".to_owned()));
    assert_eq!(key.as_deref(), Some("hdr"));
}

/// With no header the body field is used.
#[test]
fn body_used_without_header() {
    let key = resolve_partition(None, Some("body".to_owned()));
    assert_eq!(key.as_deref(), Some("body"));
}

/// With neither, the request uses the shared default partition (not rejected).
#[test]
fn missing_key_is_shared_default() {
    assert_eq!(resolve_partition(None, None), None);
}

/// Former trusted identity headers never influence the partition — only `X-Partition-Key` does.
#[test]
fn identity_headers_are_ignored() {
    let mut headers = HeaderMap::new();
    drop(headers.insert("x-workspace-id", HeaderValue::from_static("ws_acme")));
    drop(headers.insert("x-tenant-id", HeaderValue::from_static("ws_acme")));
    assert_eq!(resolve_partition(header_partition(&headers), None), None);

    drop(headers.insert("x-partition-key", HeaderValue::from_static(" p1 ")));
    assert_eq!(
        resolve_partition(header_partition(&headers), None).as_deref(),
        Some("p1"),
        "the trimmed X-Partition-Key is the only source"
    );
}
