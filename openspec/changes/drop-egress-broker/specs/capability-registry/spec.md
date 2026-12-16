## MODIFIED Requirements

### Requirement: Capability registration at host construction

The logic host SHALL be composed at construction time from a set of capability definitions,
each carrying a unique name, a JS wrapper surface, an editor type-declaration fragment, a
mandatory trust declaration, and a backend implementing the egress port. A capability name that
was never registered SHALL NOT exist in any execution context. A registered capability SHALL be
injected into an invocation only when the embedder enables it for that invocation; the request
body SHALL NOT be able to enable a capability.

#### Scenario: Registered capability is callable

- **WHEN** a host is built with a capability named `kv` and the embedder enables `kv` for an invocation
- **THEN** the capability's wrapper exists in the handler's context and its calls reach the registered backend

#### Scenario: Unregistered capability name never appears

- **WHEN** an invocation enables a capability name the host was not built with
- **THEN** no corresponding wrapper is injected and no backend is invoked

#### Scenario: Duplicate registration is rejected

- **WHEN** a host is built with two capability definitions sharing one name
- **THEN** host construction fails with a configuration error before serving any request

#### Scenario: Capability without a backend is rejected

- **WHEN** a host is built with a capability definition that has no backend bound
- **THEN** host construction fails with a configuration error before serving any request

### Requirement: Built-in capability set

The box SHALL ship exactly two in-engine built-in capabilities: `http` (script-controlled URL,
SSRF-guarded) and `s3` (signing). It SHALL NOT ship any driver-backed capability wrapper
(`db`/`mongo`/`mail`/`redis`/`amq`/`auth`) and SHALL NOT ship any out-of-process egress (broker or
box-direct). `$std.io` SHALL exist only as the in-process channel that registered, enabled
`CapabilityDef` wrappers route through; the stock server registers none and therefore exposes no
`$std.io`. Additional capabilities SHALL be user-composed via the `CapabilityDef` mechanism, which
the framework SHALL continue to expose.

#### Scenario: Only the built-ins are present in the stock server

- **WHEN** a request runs under `Profile::Full` on the stock `runlet` server
- **THEN** `$std.http` and `$std.s3` are available subject to their config, and `$std.io`, `db`, `mongo`, … are `undefined`

#### Scenario: A user-composed capability is injected like a built-in

- **WHEN** the host is built with `LogicHost::builder(...).capability(def)` and the embedder enables that capability for an invocation
- **THEN** the def's wrapper is injected and routes through `$std.io.call` under the mux invariants (metering, op limit, deadline, trust enforcement, fail-closed)

#### Scenario: The request cannot name egress

- **WHEN** an `/execute` request body carries a `config.io` member
- **THEN** it has no effect on which capabilities are injected, and no out-of-process egress is attempted

## REMOVED Requirements

### Requirement: Per-name egress routing with fallback
**Reason**: Fallback egress (per-request and builder-level) existed to reach the broker or a
box-direct endpoint; both are removed.
**Migration**: Bind a backend on each `CapabilityDef` (`with_backend`). Embedders that used
`fallback_egress` move that `Egress` onto the defs it served. See "Per-name capability routing".

### Requirement: Three-path capability extension model
**Reason**: Path (c) — `io` to a broker, and its box-direct variant — is removed with `fabricd`.
**Migration**: Use path (a) `http` to an allowlisted local service, or path (b) an in-process
`CapabilityDef`. See "Two-path capability extension model".

## ADDED Requirements

### Requirement: Per-name capability routing

The host SHALL route each capability call to the backend registered for that capability's name,
with no fallback egress. A call naming a capability that is not registered or not enabled for the
invocation SHALL fail with a classified `RESOURCE_NOT_FOUND` capability error before any backend
is invoked.

#### Scenario: Call reaches its own backend

- **WHEN** a host registers backends for `kv` and `queue`, both enabled, and a handler calls each
- **THEN** each call is served by the backend registered under its own name

#### Scenario: Unknown name fails before any backend

- **WHEN** a handler calls `$std.io.call('other', …)` for a name that is not registered or not enabled
- **THEN** the call fails with `RESOURCE_NOT_FOUND` and no backend is invoked

### Requirement: Two-path capability extension model

The framework SHALL support exactly two documented extension paths: (a) reaching a service over the
`http` capability, including an allowlisted local service; (b) compiling a `CapabilityDef` plus an
in-process backend into a consumer's own binary, where the consumer holds any driver and credentials
in its own process. Neither path SHALL require an external broker or sibling repository.

#### Scenario: Local service over http

- **WHEN** an operator names a loopback service (e.g. `localhost:8000`) in `config.http.allowed_hosts` with `debug` off
- **THEN** a handler reaches it with `$std.http` and no other egress configuration (per the `http` targeted local-service allowlist)

#### Scenario: In-process capability needs no broker

- **WHEN** a consumer builds a host with a `CapabilityDef` bound to an in-process backend
- **THEN** that capability's calls are serviced in-process with no broker or extra transport configured
