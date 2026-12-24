# Ideas

## Backend credentials and request identity

Consider supporting both operator-configured backend credentials and per-request identity
forwarding. They serve different purposes and should have separate controls.

- **Operator configuration** supplies fixed credentials or headers for a backend, such as a
  service API key. Scripts and callers must not be able to read or override these values.
- **Per-request identity** carries authenticated caller context: `org_id`, `user_id`, and an
  optional `ws_id` workspace scope. A workspace could represent a resource such as a GitHub
  repository; settle its precise meaning (for example, repository versus worktree) with the
  product's resource model. The gateway should authenticate the caller and the runner should
  verify workspace membership in the selected org before providing this context to a script or
  forwarding it to an authorized backend.

Avoid a generic per-request arbitrary-headers field. Prefer a small validated identity object or
an operator-defined allowlist and mapping of identity fields to headers, scoped to an exact
backend host and port. Apply access control and size limits, and define redirect behavior so
credentials and identity do not leak to another host. Backends should have a trusted way to
distinguish forwarded identity from caller-supplied data.

Do not include credential or identity values in logs, traces, metrics, or response metadata.
Operational logs may record that forwarding occurred without recording the values. Omitting
values from logs does not replace authorization, validation, or trust checks.

### Generic forwarding goal and current example

Keep this idea generic: the important capability is to pass trusted identity headers through the
gateway and application to an authorized backend correctly. The exact app, service layout, and
resource model should not be hard-coded into runlet. Operator-controlled mapping should define
which trusted fields are forwarded, their destination header names, and the allowed backend.

The current concrete use case is the API gateway and entitlements design. There, the gateway
authenticates the user, validates the selected org, strips client-supplied auth headers, and passes
verified identity and plan context to apps. Counted usage is reserved by the app at the point of
use rather than inferred from cached headers. See
[`api-gateway/docs/vision/entitlements-service.md`](../api-gateway/docs/vision/entitlements-service.md)
and [`api-gateway/docs/vision/gateway-orgs-and-plans.md`](../api-gateway/docs/vision/gateway-orgs-and-plans.md).

In that example, a proposed runlet runner would be one possible app boundary: it could read
gateway identity, enforce app-level policy, reserve run usage, build runlet config, set the org
partition key, attach runlet's service access token, and remove internal logs/debug data from its
public response. This is an example, not a requirement that every deployment add a runner. Org,
plan, billing, and usage authority remains with the gateway/entitlements/app layers as appropriate;
runlet should not assume ownership of them.

The current identity fields are `org_id`, `user_id`, and optional `ws_id`. A workspace could
represent a resource such as a GitHub repository; its precise meaning (for example, repository
versus worktree) should follow the product's resource model. The gateway authenticates the caller
and validates org membership; the application boundary validates any workspace belongs to that
org. Only verified, explicitly selected fields should be forwarded. Do not trust identity fields
supplied directly by an untrusted caller. Scripts may use the supplied identity as task context,
but should not choose or override it. Backend authorization still belongs to the backend over a
trusted service connection.
