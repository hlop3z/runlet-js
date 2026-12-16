## MODIFIED Requirements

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
