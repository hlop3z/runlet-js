## MODIFIED Requirements

### Requirement: Per-item admission, limits, and accounting

Each batch item SHALL individually pass the same per-request machinery as a single execute:
input validation and size limits, bulkhead admission, and per-partition fairness. A batch SHALL
NOT constitute a cheaper unit of admission than N single requests, and per-item response `meta`
SHALL carry the same usage figures a single execute reports, so a gateway can meter a batch per
item.

#### Scenario: Fairness holds under a large batch

- **WHEN** a partition submits a batch larger than its per-partition concurrency cap while another partition runs requests
- **THEN** the batch's items queue through the partition's own fairness allowance and the other partition's latency is unaffected

#### Scenario: Size limits apply per item

- **WHEN** one batch item's script or context exceeds the single-execute size limit
- **THEN** that item fails with the same input-validation error a single request would receive, and the other items still run

#### Scenario: Per-item usage is reported in item meta

- **WHEN** a batch of 3 items executes
- **THEN** each `results[i].meta` carries that item's execution figures exactly as a single `/execute` response would

### Requirement: Lifecycle invocations pass the per-invocation gates

`before` and `after` SHALL each be treated as full invocations subject to the same per-invocation
machinery as an item (input/size validation and admission); a lifecycle phase SHALL NOT be a
cheaper unit of admission than an item. I/O in `before`/`after` SHALL be gated by the execution
profile exactly as it is for an item. Lifecycle phases SHALL NOT count against the
`max_batch_items` cap — that cap governs only the fan-out width.

#### Scenario: Lifecycle phases pass input validation

- **WHEN** a batch's `before` script exceeds the single-execute size limit
- **THEN** the `before` phase fails with the same input-validation error an oversize item would receive, and (being a barrier) no item runs

#### Scenario: Lifecycle phases do not consume item slots

- **WHEN** a batch supplies exactly `max_batch_items` items plus a `before` and an `after`
- **THEN** the batch is still admitted — the lifecycle phases are fixed per-batch overhead, not counted against `max_batch_items`

#### Scenario: I/O in a lifecycle phase is gated like an item

- **WHEN** a batch's `before` attempts I/O that would be denied to an item (e.g. no egress is available, or the execution profile forbids I/O)
- **THEN** the I/O is denied exactly as it would be for an item, and (being a `before` failure) it aborts the batch as a barrier
