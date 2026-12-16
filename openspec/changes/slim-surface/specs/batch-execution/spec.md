## REMOVED Requirements

### Requirement: Batch endpoint and envelope
**Reason**: `POST /batch` is removed (slim-surface). Fan-out belongs to the gateway in front of the box.
**Migration**: Issue one `POST /execute` per item from the gateway or client (concurrently if desired). No compatibility shim exists.

### Requirement: Item independence — no atomicity
**Reason**: `POST /batch` is removed (slim-surface). Fan-out belongs to the gateway in front of the box.
**Migration**: Issue one `POST /execute` per item from the gateway or client (concurrently if desired). No compatibility shim exists.

### Requirement: Per-item admission, limits, and accounting
**Reason**: `POST /batch` is removed (slim-surface). Fan-out belongs to the gateway in front of the box.
**Migration**: Issue one `POST /execute` per item from the gateway or client (concurrently if desired). No compatibility shim exists.

### Requirement: Bounded batch resource consumption
**Reason**: `POST /batch` is removed (slim-surface). Fan-out belongs to the gateway in front of the box.
**Migration**: Issue one `POST /execute` per item from the gateway or client (concurrently if desired). No compatibility shim exists.

### Requirement: Batch-level caps
**Reason**: `POST /batch` is removed (slim-surface). Fan-out belongs to the gateway in front of the box.
**Migration**: Issue one `POST /execute` per item from the gateway or client (concurrently if desired). No compatibility shim exists.

### Requirement: Optional phased lifecycle
**Reason**: `POST /batch` is removed (slim-surface). Fan-out belongs to the gateway in front of the box.
**Migration**: Issue one `POST /execute` per item from the gateway or client (concurrently if desired). No compatibility shim exists.

### Requirement: Immutable shared context
**Reason**: `POST /batch` is removed (slim-surface). Fan-out belongs to the gateway in front of the box.
**Migration**: Issue one `POST /execute` per item from the gateway or client (concurrently if desired). No compatibility shim exists.

### Requirement: `before` is a barrier
**Reason**: `POST /batch` is removed (slim-surface). Fan-out belongs to the gateway in front of the box.
**Migration**: Issue one `POST /execute` per item from the gateway or client (concurrently if desired). No compatibility shim exists.

### Requirement: `after` reduces results into a summary
**Reason**: `POST /batch` is removed (slim-surface). Fan-out belongs to the gateway in front of the box.
**Migration**: Issue one `POST /execute` per item from the gateway or client (concurrently if desired). No compatibility shim exists.

### Requirement: Lifecycle invocations pass the per-invocation gates
**Reason**: `POST /batch` is removed (slim-surface). Fan-out belongs to the gateway in front of the box.
**Migration**: Issue one `POST /execute` per item from the gateway or client (concurrently if desired). No compatibility shim exists.
