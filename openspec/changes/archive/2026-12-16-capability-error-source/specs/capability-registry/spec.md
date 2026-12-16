## ADDED Requirements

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
