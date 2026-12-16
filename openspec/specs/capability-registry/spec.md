# capability-registry Specification

## Purpose

The composable extension model for the logic host. A capability is a first-class value —
`CapabilityDef` (name + JS wrapper + editor type fragment + mandatory trust declaration + backend)
— registered on the host at construction via a builder, replacing a hard-coded capability list. The
host routes each capability call through a per-name mux to that capability's in-process backend
(no fallback egress), enforces
the sandbox invariants centrally and fail-closed, applies the SSRF guard for script-controlled
targets, excludes all I/O under the deterministic profile, and generates the editor type surface
from the registered set. Rationale: `docs/design/composable-core.md`, `CLAUDE.md`.
## Requirements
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

### Requirement: Capability-owned editor type surface

Each capability definition SHALL carry its own editor type-declaration (`.d.ts`) fragment
alongside its JS wrapper, so a capability cannot be added without its types. The single
`container/types.d.ts` consumed by editors SHALL be machine-assembled from an always-on core
base fragment plus the fragment of each registered capability — never hand-maintained as a
monolith — and a build-time check SHALL fail if the checked-in file diverges from what the
registered set generates.

#### Scenario: Type fragment ships with the capability

- **WHEN** the generated `container/types.d.ts` is assembled for a host
- **THEN** it contains the core base declarations plus exactly the type fragment of each registered capability, and no fragment for an unregistered capability

#### Scenario: Drift between registry and checked-in types is caught

- **WHEN** a capability's JS surface changes but its `.d.ts` fragment (or the regenerated `container/types.d.ts`) is not updated
- **THEN** the drift-guard check fails in CI rather than shipping stale autocomplete

### Requirement: Mandatory trust-model declaration

Every capability definition SHALL declare its target trust model: operator-supplied
(connection targets come from operator config; no SSRF restriction) or script-controlled
(targets come from script input; the framework applies the SSRF guard — host allowlist,
private/internal IP blocking). The framework SHALL enforce the declared model; capability
authors cannot opt out of the guard for script-controlled targets.

#### Scenario: Script-controlled capability gets the SSRF guard

- **WHEN** a capability declared script-controlled receives a call targeting a private/internal address not allowed by its SSRF policy
- **THEN** the call is rejected with a classified capability error before any connection is attempted

#### Scenario: Operator-supplied capability connects to configured targets

- **WHEN** a capability declared operator-supplied resolves a logical resource to an internal host from operator config
- **THEN** the connection is permitted (no SSRF block) — the db/mail trust model

### Requirement: Uniform sandbox invariants for registered capabilities

Every call through a registered capability SHALL pass the central per-request enforcement:
the op-count limit check, per-op metering drained into the response metadata, propagation of
the execution deadline to the backend, and mapping of backend errors into the classified
capability-error envelope (preserving `code`, `owner`, and `retryable`). Capability authors
SHALL NOT be able to bypass these controls.

#### Scenario: Custom capability is metered and limited

- **WHEN** a handler exceeds `max_ops` using only a dev-registered capability
- **THEN** the offending call fails with the same operation-limit error a built-in capability produces

#### Scenario: Backend error round-trips classified

- **WHEN** a registered backend returns an egress error marked retryable
- **THEN** the script observes a tagged capability error and the response error envelope carries the backend's `code` with `retryable: true`

#### Scenario: Mux fails closed on internal error

- **WHEN** the central enforcement itself errors while processing a call (e.g. the op-metering, deadline-clock read, or trust-policy evaluation fails or panics)
- **THEN** the call is denied with a classified error and no connection is attempted — the mux never falls through to executing the I/O when its own guard cannot be evaluated

### Requirement: Bounded and enumerated mux-bypass surface

The host SHALL enumerate every authority reachable from a script that is not mediated by the
capability mux as a reviewed bypass of the central enforcement. That set is the in-engine `http`
capability plus ambient primitives such as the wall clock, entropy/RNG and process exit. Under
the deterministic profile these ambient authorities SHALL be removed from the context, not merely
gated. A registered-but-disabled import is not acceptable.

#### Scenario: Ambient authority is removed, not gated, under deterministic profile

- **WHEN** an invocation runs with the deterministic profile
- **THEN** the neutralized ambient authorities (time, randomness — the `datetime` clock and `$std` crypto entropy) are absent from the context such that a script cannot re-reach them, rather than present-but-stubbed in a way that could be un-gated by a later change

#### Scenario: The in-engine capability is declared as a mux bypass

- **WHEN** the `http` capability is injected (it carries its own in-engine code and does not route through the egress mux)
- **THEN** it still enforces its own trust model by applying the SSRF guard, and it is documented in the enumerated bypass surface, so its omission from central mediation is a reviewed decision rather than an oversight

### Requirement: Deterministic profile excludes all I/O capabilities

Under the deterministic execution profile the host SHALL inject no registered I/O capability,
regardless of request config or registration.

#### Scenario: Deterministic run has no capability globals

- **WHEN** an invocation runs with the deterministic profile and the host has capabilities registered
- **THEN** no capability global exists in the context and no backend is reachable from the script

### Requirement: Built-in capability set

The box SHALL ship exactly one in-engine built-in capability: `http` (script-controlled URL,
SSRF-guarded). It SHALL NOT ship any object-store signing capability (`s3`) or any driver-backed
capability wrapper (`db`/`mongo`/`mail`/`redis`/`amq`/`auth`), and it SHALL NOT ship any
out-of-process egress (broker or box-direct). `$std.io` SHALL exist only as the in-process channel
that registered, enabled `CapabilityDef` wrappers route through. The stock server registers none
and therefore exposes no `$std.io`. Additional capabilities SHALL be user-composed via the
`CapabilityDef` mechanism, which the framework SHALL continue to expose.

#### Scenario: Only the built-in is present in the stock server

- **WHEN** a request runs under `Profile::Full` on the stock `runlet` server
- **THEN** `$std.http` is available subject to its config, and `$std.s3`, `$std.io`, `db`, `mongo`, … are `undefined`

#### Scenario: A user-composed capability is injected like a built-in

- **WHEN** the host is built with `LogicHost::builder(...).capability(def)` and the embedder enables that capability for an invocation
- **THEN** the def's wrapper is injected and routes through `$std.io.call` under the mux invariants (metering, op limit, deadline, trust enforcement, fail-closed)

#### Scenario: The request cannot name egress

- **WHEN** an `/execute` request body carries a `config.io` member
- **THEN** it has no effect on which capabilities are injected, and no out-of-process egress is attempted

### Requirement: Minimal core build

The core crate SHALL build with default features disabled and link no network I/O. It SHALL
expose exactly one capability feature, `http` (the in-engine, code-carrying capability). The
former `s3` feature and the per-driver-capability features SHALL NOT exist.

#### Scenario: Deterministic-only consumer

- **WHEN** a consumer depends on the core crate with `default-features = false`
- **THEN** the build succeeds and links no HTTP client, driver, or network dependency

#### Scenario: Vestigial features removed

- **WHEN** a consumer enables a removed feature name (e.g. `s3` or `db`) on the core crate
- **THEN** the build fails with an unknown-feature error (registration replaces feature gating)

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

### Requirement: Capability error source is the registered name

The system SHALL classify every error produced by a call routed through the capability mux — whether
raised by the capability's backend or by the mux itself (unregistered/unenabled name, SSRF block,
fail-closed enforcement) — and SHALL report it as a capability error (`type: "capability"`) whose `source` is the registered name of the
capability the script called; a call naming no registered capability SHALL use the fixed source `io`
(a script-chosen string SHALL never become a `source`). The backend SHALL NOT be able to choose a different `source`. The `message`
for a composed capability's error SHALL be a single generic, secret-free text that does not depend on the
capability's name or the backend's raw error. The built-in `http` capability SHALL keep the source `api`.
The fixed driver-era sources (`db`, `mongo`, `mail`, `redis`, `amq`, `auth`) SHALL NOT exist as special
cases: such a name is a source only when a capability is registered under it.

#### Scenario: Backend error carries the capability's name

- **WHEN** a script calls a composed capability registered as `kv` and its backend returns an error with code `KV_BAD_PAYLOAD`, and the script does not catch it
- **THEN** the response error has `type: "capability"`, `source: "kv"`, `code: "KV_BAD_PAYLOAD"`, and the generic capability message

#### Scenario: Backend cannot spoof the source

- **WHEN** the backend of capability `orders` fails a call
- **THEN** the classified error's `source` is `orders`, regardless of what the backend reports as its origin

#### Scenario: Mux fault classifies as a capability error

- **WHEN** a script calls `$std.io.call('secret', …)` for a name that is registered but not enabled for the invocation, and does not catch the throw
- **THEN** the response error has `type: "capability"`, `source: "secret"`, `code: "RESOURCE_NOT_FOUND"`, owner `developer`

#### Scenario: Unregistered name uses the io source

- **WHEN** a script calls `$std.io.call('nope', …)` and no capability is registered as `nope`, and does not catch the throw
- **THEN** the response error has `type: "capability"`, `source: "io"`, `code: "RESOURCE_NOT_FOUND"`

#### Scenario: Tag naming an unknown source is a script error

- **WHEN** a handler throws an object carrying a `__runlet` tag whose `source` is neither a fixed source (`request`, `engine`, `handler`, `api`, `io`) nor a registered capability name
- **THEN** the error is classified as a script error owned by the developer

#### Scenario: Built-in http keeps its source

- **WHEN** an `http` call fails at the transport level
- **THEN** the in-band error payload's `source` is `api`

### Requirement: Fixed source tags are reserved names

The registry SHALL reject, at host construction, a capability registered under a fixed source tag
(`request`, `engine`, `handler`, `api`, `io`).

#### Scenario: Registering a reserved name fails

- **WHEN** an embedder registers a `CapabilityDef` named `io`
- **THEN** host construction fails with a reserved-name error before any request is served
