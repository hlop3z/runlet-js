## MODIFIED Requirements

### Requirement: `$std` is the canonical namespace of built-ins

The system SHALL expose a single namespace object `$std` that contains every built-in the
sandbox provides — value-utils (`money`, `decimal`, `text`, `datetime`, `list`, `dict`,
`template`), capabilities (`io`, `http` — subject to their existing profile/config
gating), the runtime helpers formerly under `$sys` (`crypto`, `env`, `secrets`), and the
channels (`json`, `log`, `emit`). Each built-in SHALL be defined exactly once, as a member of
`$std`; there SHALL be no independently-defined bare-global copy.

#### Scenario: Every built-in is reachable through `$std`

- **WHEN** a handler runs under `Profile::Full` with capabilities configured
- **THEN** `$std.money`, `$std.decimal`, `$std.text`, `$std.datetime`, `$std.list`,
  `$std.dict`, `$std.template`, `$std.io`, `$std.http`, `$std.crypto`, `$std.env`,
  `$std.secrets`, `$std.json`, `$std.log`, and `$std.emit` are all defined

#### Scenario: Crypto stays grouped, env/secrets hoisted

- **WHEN** the handler reads the relocated `$sys` members
- **THEN** the crypto/codec surface is grouped under `$std.crypto.*` (e.g.
  `$std.crypto.sha256`, `$std.crypto.hmac`, `$std.crypto.base64`) and the operator
  surfaces are at `$std.env` and `$std.secrets`

#### Scenario: Capability gating is unchanged, only the path moves

- **WHEN** a request does not configure the `io` capability (or runs under
  `Profile::Deterministic`)
- **THEN** `$std.io` is `undefined`, exactly as the bare `io` global was previously absent

#### Scenario: `$std.template` is a pure both-profile member, not a bare global

- **WHEN** a handler runs under either `Profile::Full` or `Profile::Deterministic`
- **THEN** `$std.template` is defined, and the bare identifier `template` is undefined (it is a
  namespace-only value-util, never mirrored to a global, consistent with `datetime`/`list`/
  `dict`/`text`)

### Requirement: Bare globals are a projection of `$std`

The system SHALL derive its bare globals from a single declarative exposure list that maps
selected `$std` members onto `globalThis`. Each exposed global SHALL be the *same object
reference* as its `$std` member. After this change the only globals the sandbox injects
SHALL be `$std`, `$` (mapped to `$std.money`), `json` (`$std.json`), `log` (`$std.log`),
and `emit` (`$std.emit`). The former bare globals `money`, `Decimal`, `datetime`, `text`,
`list`, `dict`, `io`, and `http` SHALL NOT be injected. `s3` is no longer a built-in at all.

#### Scenario: Exposed globals are identity-equal to their `$std` members

- **WHEN** the handler compares an exposed global to its namespace member
- **THEN** `$ === $std.money`, `json === $std.json`, `log === $std.log`, and
  `emit === $std.emit` are all `true`

#### Scenario: Former bare util globals are removed

- **WHEN** the handler references `money`, `Decimal`, `datetime`, `text`, `list`, `dict`,
  `io`, or `http` as a bare identifier
- **THEN** each is undefined (a reference error / `typeof === "undefined"`), and the value
  is reachable only via `$std.<name>` (or `$` for money)

#### Scenario: Destructuring the namespace works

- **WHEN** the handler writes `const { io, http, list } = $std`
- **THEN** the destructured bindings are the same capability/util objects as `$std.io`,
  `$std.http`, and `$std.list`
