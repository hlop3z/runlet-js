# resilience Specification

## Purpose

Defense-in-depth so a slow or dead downstream can't breach the SLO: a concurrency bulkhead,
per-partition fairness, and the execution wall-clock deadline that bounds every outbound call.
Downstream-specific timeouts, poolers and breakers belong to the service behind `http`.
Rationale, measured A/B results, and the async-Rust lessons: `docs/design/resilience.md`.
Operator deployment guidance: `docs/deployment.md`.
## Requirements
### Requirement: Concurrency bulkhead (Tier 1)

The system SHALL bound concurrent executions with `max_concurrent_executions`, fast-failing
excess load rather than queueing.

#### Scenario: Shed on saturation

- **WHEN** the bulkhead is saturated and another request arrives
- **THEN** it fast-fails with HTTP 503 (+ `Retry-After`) and error code `OVERLOADED` (retryable, owner operator)

#### Scenario: Cheap rejections do not consume a permit

- **WHEN** a request is malformed, oversized, or names an unknown key
- **THEN** it is rejected before taking an execution permit

### Requirement: Per-partition fairness (Tier 5)

The system SHALL optionally cap concurrency per partition key so a noisy caller cannot
monopolize a pod while global capacity remains. The partition key SHALL be the caller-supplied
`X-Partition-Key` header, falling back to the `partition` body field; when neither is supplied the
request SHALL use a shared default partition. The box SHALL NOT derive the partition from any
identity; the gateway in front of it is responsible for setting a key per tenant.

#### Scenario: Noisy partition sheds on its own share

- **WHEN** `max_concurrent_per_partition` is set and one partition exceeds its share
- **THEN** that partition's excess fast-fails HTTP 503 (+ `Retry-After`) `PARTITION_OVERLOADED` (retryable, owner caller) while other partitions are unaffected

#### Scenario: Partition key source and echo

- **WHEN** a request supplies a partition via the `X-Partition-Key` header and/or a `partition` body field
- **THEN** the header takes precedence and the resolved value is echoed in `meta.partition`

#### Scenario: Missing partition key uses the shared default

- **WHEN** a request supplies neither the header nor the body field
- **THEN** the request is admitted under the shared default partition and is not rejected for lacking a key

#### Scenario: Identity headers do not influence the partition

- **WHEN** a request carries former trusted identity headers (for example a tenant id header) but no `X-Partition-Key`
- **THEN** those headers are ignored and the request uses the shared default partition

### Requirement: Parallel execution scaling

The system SHALL execute admitted concurrent requests in parallel across the available CPU cores, so
that aggregate execution throughput increases with the number of concurrent workers up to the core
count. Concurrent executions SHALL NOT serialize on a shared process-global resource (such as the
memory allocator), so the Tier 1 concurrency bulkhead's admitted parallelism translates into
cross-core throughput rather than being negated by a serialized execution substrate. This is a
non-functional guarantee: it changes no `/execute` output, sandbox isolation, or determinism
property, only the throughput achieved under concurrency.

Rationale, the sweep methodology, and the measured before/after figures (root cause: musl-`malloc`
lock contention; fix: a scalable per-thread-arena global allocator): `docs/design/allocator-scaling.md`.

#### Scenario: Throughput scales with concurrent workers

- **WHEN** N worker threads (with N no greater than the host core count) each run compute-only
  executions concurrently on a warm host
- **THEN** aggregate throughput increases materially with N (approximately proportional to N),
  rather than remaining flat at the single-worker rate

#### Scenario: Executions do not serialize on the allocator

- **WHEN** many executions run concurrently across cores, each allocating and freeing heavily inside
  the QuickJS engine
- **THEN** per-core throughput efficiency stays high (it does not collapse toward the
  one-execution-at-a-time rate), because allocation is served by a scalable, per-thread-arena
  allocator rather than a globally serialized one

#### Scenario: Single-threaded throughput not regressed

- **WHEN** a single worker runs executions with no added concurrency
- **THEN** single-worker throughput is no lower than before the change (the scalable allocator does
  not regress the uncontended path)

