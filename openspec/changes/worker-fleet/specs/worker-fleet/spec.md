# Spec Delta

## Purpose

Defines how trusted worker processes authenticate to the control plane, lease queued attempts, and return execution outputs without direct access to control-plane storage.

## ADDED Requirements

### Requirement: Operators manage worker credentials

The system SHALL let an authenticated operator issue a named bearer token for one worker and revoke that token. It SHALL return the raw token only once and store only its SHA-256 hash. Revocation SHALL prevent the next worker API request from authenticating.

#### Scenario: Operator issues a worker token

- **WHEN** an operator creates a worker credential
- **THEN** the response contains the worker id and raw token once
- **AND** the database stores only the token hash

#### Scenario: Non-operator cannot manage worker credentials

- **WHEN** a signed-in non-operator requests worker credential management
- **THEN** the control plane returns `404` without exposing worker records

#### Scenario: Revoked worker token is rejected

- **WHEN** a worker presents a revoked token to any worker API route
- **THEN** the control plane returns `401`
- **AND** it does not return attempt data

### Requirement: Workers access attempts only through the worker API

The worker API SHALL authenticate each request with a worker bearer token and scope the request to that token's worker identity. Workers SHALL NOT receive database credentials, control-plane repository credentials, or unrestricted project data.

#### Scenario: Worker authenticates to the lease endpoint

- **WHEN** an active worker presents its bearer token to the worker API
- **THEN** the control plane identifies the request as that worker
- **AND** returns only work leased to that worker

#### Scenario: Worker cannot report for another worker's lease

- **WHEN** a worker reports progress using a lease owned by a different worker
- **THEN** the control plane returns `409`
- **AND** leaves the attempt unchanged

### Requirement: Workers lease attempts with expiring ownership

The worker API SHALL atomically lease the oldest eligible attempt, set an expiry, and return its current checkpoint and required inputs. A heartbeat SHALL extend an active lease. Lease mutations SHALL use a fencing value so stale workers cannot report after ownership changes.

#### Scenario: Worker leases the oldest eligible attempt

- **WHEN** a worker requests work while an attempt is eligible
- **THEN** the control plane leases the oldest attempt for that worker
- **AND** returns the lease expiry, fencing value, attempt, and execution inputs

#### Scenario: Heartbeat extends a lease

- **WHEN** the current lease owner heartbeats before expiry
- **THEN** the control plane extends the expiry and returns the new expiry

#### Scenario: Expired lease cannot be renewed

- **WHEN** a worker heartbeats after its lease expires
- **THEN** the control plane rejects the heartbeat
- **AND** does not restore the old fencing value

### Requirement: Workers report execution through validated operations

The worker API SHALL accept stage transitions, curated attempt logs, structured agent results, and output artifacts only for the current lease. The control plane SHALL validate transitions and payloads before persisting them. A worker SHALL explicitly release a lease after it finishes or abandons its work.

#### Scenario: Worker reports a legal stage transition

- **WHEN** the current lease owner reports the next legal pipeline stage
- **THEN** the control plane records the stage and an append-only timestamped log entry

#### Scenario: Worker reports an invalid transition

- **WHEN** a worker reports a stage that is not legal from the current stage
- **THEN** the control plane returns `409`
- **AND** leaves the attempt unchanged

#### Scenario: Stale worker cannot overwrite accepted output

- **WHEN** a worker reports a result using an old fencing value
- **THEN** the control plane returns `409`
- **AND** preserves the current result and artifacts

### Requirement: Attempt artifacts cross the API boundary explicitly

Workers SHALL transfer generated source and build output as attempt-scoped archives through the worker API. The control plane SHALL validate size and content digests, store accepted archives in its artifact directory, and expose only the current lease's upload and download operations. Repository commits and deployment activation SHALL remain control-plane operations.

#### Scenario: Worker uploads generated source

- **WHEN** a current lease owner uploads a generated-source archive with a matching digest
- **THEN** the control plane stores it under the attempt id and records its digest
- **AND** the worker receives an acknowledgement

#### Scenario: Invalid artifact is rejected

- **WHEN** an upload exceeds the configured size limit or its digest does not match
- **THEN** the control plane rejects the upload
- **AND** it does not replace the previously accepted artifact

#### Scenario: Gate checkpoint retains staged output

- **WHEN** an attempt reaches a workflow gate after deployment staging
- **THEN** the control plane retains the staged artifact and deployment checkpoint
- **AND** the worker lease is released while the attempt waits
