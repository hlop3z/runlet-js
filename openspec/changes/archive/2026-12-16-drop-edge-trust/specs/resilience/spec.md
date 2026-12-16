## MODIFIED Requirements

### Requirement: Per-partition fairness (Tier 5)

The system SHALL optionally cap concurrency per partition key so a noisy caller cannot
monopolize a pod while global capacity remains. The partition key SHALL be the caller-supplied
`X-Partition-Key` header, falling back to the `partition` body field; when neither is supplied the
request SHALL use a shared default partition. The box SHALL NOT derive the partition from any
identity; the gateway in front of it is responsible for setting a key per tenant.

#### Scenario: Noisy partition sheds on its own share

- **WHEN** `max_concurrent_per_partition` is set and one partition exceeds its share
- **THEN** that partition's excess fast-fails HTTP 429 `PARTITION_OVERLOADED` (retryable, owner caller) while other partitions are unaffected

#### Scenario: Partition key source and echo

- **WHEN** a request supplies a partition via the `X-Partition-Key` header and/or a `partition` body field
- **THEN** the header takes precedence and the resolved value is echoed in `meta.partition`

#### Scenario: Missing partition key uses the shared default

- **WHEN** a request supplies neither the header nor the body field
- **THEN** the request is admitted under the shared default partition and is not rejected for lacking a key

#### Scenario: Identity headers do not influence the partition

- **WHEN** a request carries former trusted identity headers (for example a tenant id header) but no `X-Partition-Key`
- **THEN** those headers are ignored and the request uses the shared default partition
