## REMOVED Requirements

### Requirement: Opt-in injection via config.s3
**Reason**: The in-engine `s3` capability is removed (slim-surface). It pinned one vendor signing scheme (SigV4) into the engine and made the box hold a backend credential.
**Migration**: Run a presign/storage service next to the box and call it with `$std.http` against an allowlisted `host:port`, or compile a `CapabilityDef` into your own binary. No compatibility shim exists.

### Requirement: Presign operations are pure crypto with no network
**Reason**: The in-engine `s3` capability is removed (slim-surface). It pinned one vendor signing scheme (SigV4) into the engine and made the box hold a backend credential.
**Migration**: Run a presign/storage service next to the box and call it with `$std.http` against an allowlisted `host:port`, or compile a `CapabilityDef` into your own binary. No compatibility shim exists.

### Requirement: Presigned POST form upload with config-only size cap
**Reason**: The in-engine `s3` capability is removed (slim-surface). It pinned one vendor signing scheme (SigV4) into the engine and made the box hold a backend credential.
**Migration**: Run a presign/storage service next to the box and call it with `$std.http` against an allowlisted `host:port`, or compile a `CapabilityDef` into your own binary. No compatibility shim exists.

### Requirement: Link lifetime defaulted and clamped
**Reason**: The in-engine `s3` capability is removed (slim-surface). It pinned one vendor signing scheme (SigV4) into the engine and made the box hold a backend credential.
**Migration**: Run a presign/storage service next to the box and call it with `$std.http` against an allowlisted `host:port`, or compile a `CapabilityDef` into your own binary. No compatibility shim exists.

### Requirement: Operator-supplied endpoint under the http SSRF guard
**Reason**: The in-engine `s3` capability is removed (slim-surface). It pinned one vendor signing scheme (SigV4) into the engine and made the box hold a backend credential.
**Migration**: Run a presign/storage service next to the box and call it with `$std.http` against an allowlisted `host:port`, or compile a `CapabilityDef` into your own binary. No compatibility shim exists.

### Requirement: Usage listing connects to the store and paginates
**Reason**: The in-engine `s3` capability is removed (slim-surface). It pinned one vendor signing scheme (SigV4) into the engine and made the box hold a backend credential.
**Migration**: Run a presign/storage service next to the box and call it with `$std.http` against an allowlisted `host:port`, or compile a `CapabilityDef` into your own binary. No compatibility shim exists.

### Requirement: Destructive delete gated behind allow_delete
**Reason**: The in-engine `s3` capability is removed (slim-surface). It pinned one vendor signing scheme (SigV4) into the engine and made the box hold a backend credential.
**Migration**: Run a presign/storage service next to the box and call it with `$std.http` against an allowlisted `host:port`, or compile a `CapabilityDef` into your own binary. No compatibility shim exists.

### Requirement: Operations metered into meta.s3_requests
**Reason**: The in-engine `s3` capability is removed (slim-surface). It pinned one vendor signing scheme (SigV4) into the engine and made the box hold a backend credential.
**Migration**: Run a presign/storage service next to the box and call it with `$std.http` against an allowlisted `host:port`, or compile a `CapabilityDef` into your own binary. No compatibility shim exists.
