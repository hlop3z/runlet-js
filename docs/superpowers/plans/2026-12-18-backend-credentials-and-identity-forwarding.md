# Backend Credentials and Request Identity Forwarding Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:subagent-driven-development` or `superpowers:executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let operators attach fixed backend credentials and let a trusted gateway pass a small verified identity object through runlet to scripts and explicitly authorized backends, without exposing operator credentials to JavaScript or allowing request identity to broaden access.

**Architecture:** Keep operator credentials in server configuration, separate from `ExecRequest` and `RequestConfig`. Add an optional, typed request identity object (`org_id`, `user_id`, optional `ws_id`) supplied by the authenticated gateway. Scripts may read this object as task context, but cannot mutate the trusted copy used for forwarding. Extend the existing `$std.http` path so operator-defined identity mappings and fixed headers are injected only for an exact configured backend origin; preserve existing request-header filtering and per-hop redirect validation. Runlet does not authenticate end users, validate organization/workspace membership, define resource semantics, or make authorization decisions.

**Tech Stack:** Rust (axum/serde/reqwest), `runlet-core` HTTP capability and transport seam, QuickJS injected JS surface, JSON server config.

**Spec:** [`IDEAS.md`](../../../IDEAS.md), section "Backend credentials and request identity".

## Global Constraints

- Operator-configured credentials are fixed for a backend; scripts and callers cannot read or override them.
- Per-request identity is a small validated object, not arbitrary headers; only explicitly selected trusted fields may be mapped to an exact backend host and port.
- Authenticate the caller and verify org/workspace membership before forwarding identity; backends authorize over a trusted service connection.
- Do not include credential or identity values in logs, traces, metrics, or response metadata.
- Keep the generic forwarding capability independent of the API gateway example and its org, plan, billing, or usage model.

## Review Focus

1. Credential isolation: scripts cannot read or override operator values; telemetry and responses contain no values.
2. Spoof resistance: caller context, headers, and script mutations cannot replace host-verified identity.
3. Destination confinement: forwarding applies only to the configured exact origin, including redirects.
4. Compatibility: absent new configuration, current request schema, `$std.http`, and response envelope stay unchanged.
5. Policy boundary: membership, plans, quotas, usage, billing, and backend authorization remain outside runlet.

---

## Boundaries and decisions

- Authentication of the caller and verification of `org_id`, `user_id`, and `ws_id` happen before the request reaches runlet. The gateway is trusted to supply verified values; possession of the existing `/execute` service credential remains the runlet-side trust boundary.
- The identity object is optional, closed-schema, size-limited, validated, and distinct from caller `context` and `config`. Unknown identity fields fail request validation. No arbitrary identity map or arbitrary header bag is added.
- Workspace meaning remains deployment-owned. Runlet treats `ws_id` as an opaque bounded identifier and does not assume repository, worktree, or any other resource model.
- Operator headers and identity mappings are operator-only config. Their destination is an exact origin (scheme + host + effective port); no wildcard host, suffix match, URL path scope, or request-controlled destination is allowed.
- Configured credential values must not enter JS, response fields, `meta`, traces, metrics, or logs. Prefer environment-variable references for secret values; never place resolved values in debug formatting. Non-secret fixed headers may be configured directly. Resolve and validate references at startup, failing closed when missing or malformed.
- Identity mapping is an explicit allowlist from the supported identity fields to operator-selected header names. Mapping collisions with fixed credentials, protected HTTP headers, or duplicate destinations fail startup. Do not forward identity by default.
- Redirects must not carry configured credentials or identity to a different origin. Same-origin redirects may preserve them only if each hop remains within the configured exact origin; test both same-origin and cross-origin behavior. Continue validating redirect schemes and SSRF policy on every hop.
- The default configuration has no forwarding behavior and no per-request cost beyond existing request handling. Existing capability composition remains explicit; this plan does not add arbitrary drivers or server-side backend authorization.
- Product decision before implementation: whether this feature is enabled only in the stock HTTP server or also exposed through a public `runlet-core` builder API. Recommended first increment: server-only operator config and the existing HTTP capability; keep a core seam if needed, but do not expand the public API without a concrete embedder use case.

## Phase 0 — Resolve the interface and security review

### Task 1: Freeze the request and config contracts

- [ ] Decide whether `/execute` accepts the identity object in the JSON body, a gateway-only header contract, or both. Recommended: a closed-schema `identity` body property, because it is validated as one object and cannot be confused with `$std.http` caller headers; document that only the authenticated gateway may call this route.
- [ ] Choose per-field maximum lengths and allowed character sets for IDs; define empty/null behavior and whether whitespace is rejected or normalized. Prefer reject-over-normalize.
- [ ] Define config schema for exact backend origin, fixed header values or secret references, and identity field-to-header mappings. Reject duplicate origins after canonicalization and duplicate header names after case-insensitive normalization.
- [ ] Define whether scripts receive `ctx.identity` automatically or through a separate JS API. Recommended: add a host-owned, read-only identity value to handler context without merging it into caller-provided context; fail on collision only if the public shape requires a merge.
- [ ] Resolve the core-library exposure decision above and the supported origin normalization rules (default ports, IDNA, IPv6 literals).
- [ ] Update this plan and the design note before implementation if any decision differs from the recommendations.

## Phase 1 — Server-side contracts and configuration

### Task 2: Add typed identity and forwarding configuration

**Files:** `crates/runlet/src/handler/types.rs`, `crates/runlet/src/config/mod.rs`, config example/schema docs, and focused unit tests.

- [ ] Add a closed-schema optional identity type with `org_id`, `user_id`, and optional `ws_id`; use `deny_unknown_fields`, bounded validation, and avoid serializing values in diagnostics.
- [ ] Add operator-only backend forwarding config: exact origin, fixed headers (literal or env reference), and explicit supported-field mappings. Validate names, values, collisions, origins, references, and size limits at startup.
- [ ] Resolve secret references once during boot into a non-debuggable/zeroizing representation where practical; ensure error messages identify the config key but never its value.
- [ ] Keep the operator config out of request serde types and out of the engine's `$std.secrets` object.
- [ ] Ensure omission of all new config leaves the current app state and engine behavior unchanged.

## Phase 2 — Trusted identity delivery to scripts

### Task 3: Carry identity through the host invocation without merging trust domains

**Files:** `crates/runlet/src/handler/`, `crates/runlet-core/src/host.rs`, `crates/runlet-core/src/engine/`, relevant JS declarations and docs.

- [ ] Validate the optional request identity before permits/execution, returning the existing malformed-request envelope for invalid input.
- [ ] Thread validated identity separately from untrusted `context` through the HTTP adapter and invocation. Do not derive identity from `context`, partition keys, trace headers, or script values.
- [ ] Expose a read-only identity object to the handler only when present; decide and document whether absent identity yields `undefined`, `null`, or an empty object. Keep `org_id`/`user_id`/`ws_id` fields explicit.
- [ ] Prevent mutation of identity from affecting the host copy used for downstream forwarding. A frozen JS projection is useful for script clarity but is not the security boundary.
- [ ] Confirm existing host callers that omit identity continue to compile and behave the same; use an optional builder field or a compatible default.

## Phase 3 — Exact-origin outbound forwarding

### Task 4: Apply operator headers in the trusted HTTP path

**Files:** `crates/runlet-core/src/http/`, `crates/runlet-core/src/capability.rs`, `crates/runlet/src/handler/` and config wiring.

- [ ] Pass the operator-resolved forwarding policy and immutable request identity to the transport without exposing either to JS.
- [ ] At request dispatch, match the final request URL against one canonical exact origin and construct outbound headers from operator fixed headers plus only the configured identity fields.
- [ ] Keep script-supplied headers separate. Reject or strip attempts to set reserved/protected headers and ensure they cannot replace operator values; do not add a generic arbitrary-header passthrough.
- [ ] Apply forwarding only to explicitly enabled destinations. Requests to all other allowed hosts use today's behavior with no operator credential or identity headers.
- [ ] Revisit redirect handling in `docs/superpowers/specs/` and transport implementation: prevent cross-origin credential/identity forwarding even when redirects are followed; retain per-hop scheme, host, port, and SSRF checks.
- [ ] Preserve the `HttpTransport` seam. Define how deterministic fixtures observe forwarded headers without persisting secrets into test snapshots or request metadata.
- [ ] Ensure telemetry records only that forwarding occurred, if needed, and never includes header values or identity values.

## Phase 4 — Tests and documentation

### Task 5: Pin security invariants and compatibility

**Tests to add (do not log raw identities or credentials):**

- [ ] Request schema tests for optional identity, required fields, unknown fields, invalid/oversized values, and no influence from same-named `context` fields.
- [ ] Config tests for exact-origin canonicalization, malformed schemes/ports/headers, duplicate mappings, protected headers, missing secret references, and default-off behavior.
- [ ] HTTP transport tests proving fixed headers and selected identity fields arrive only at the exact configured origin and cannot be overridden by script headers.
- [ ] Redirect tests proving same-origin policy and no secret/identity leakage to a different origin, including a scheme or port change.
- [ ] Script tests proving identity is available as task context but script mutation does not change forwarded values; no credential value is available in `$std`, context, response, or error details.
- [ ] Telemetry tests/assertions proving identity and secret values never appear in logs, traces, metrics, or response metadata.
- [ ] Regression tests showing no-config behavior and existing `allowed_hosts`, redirects, fixture transport, and `runlet-core` embedders remain unchanged.

### Task 6: Document the trust contract

- [ ] Add a focused design document under `docs/design/` describing the gateway-to-runlet trust boundary, config examples, exact-origin matching, redirect rules, limits, secret sourcing, and failure behavior.
- [ ] Update `docs/deployment.md` and `README.md` to explain that credentials are operator-owned, identity is gateway-verified task context, and the backend remains responsible for authorization over the trusted service connection.
- [ ] Update `PROJECT.md` deliberately: revise the “no box-side identity” decision only to describe transport of caller-verified identity. Preserve the explicit statement that runlet does not authenticate end users or own tenant authorization, quota, billing, or audit.
- [ ] Keep the current `IDEAS.md` generic goal and example distinctions; mark the item planned only after the design is accepted, and avoid hard-coding the API-gateway example into runlet's contracts.
- [ ] Document config migration and deployment requirement: only the gateway should be able to call `/execute`; protect config/env values and avoid body logging at the edge.

## Gates and sequencing

- Build and test Rust inside the repository's `runlet_build` Docker container, following existing Superpowers plans; native Cargo is documented as blocked by WDAC.
- Run focused tests after each task, then the repository's established fmt, clippy, workspace test, and no-default-features gates before merge. Do not use telemetry output containing real credential values in tests.
- Suggested delivery: Phase 0 design/security review as one reviewable change; Phases 1–3 implementation behind default-off config; Phase 4 docs and full gates. Do not bundle unrelated gateway, billing, or runner work into this change.

## Open risks

- **Trust boundary ambiguity:** `access_token` authenticates the gateway-to-box caller, not an end user. Deployments that allow other callers to reach `/execute` must not enable identity forwarding.
- **Host canonicalization:** IDNA, IPv6, default ports, and redirects must use one canonicalization implementation to avoid mismatched policy checks.
- **Secret lifetime:** resolved credentials stay resident in process memory; minimize copies and ensure `Debug`, error, and tracing paths redact them.
- **Script context convention:** adding a built-in identity property may collide with user context conventions; settle this in Phase 0 without silently overwriting caller data.
- **Forwarded-header trust:** a backend must know which service connection or headers are trusted and must not treat caller-supplied equivalents as authenticated identity.
