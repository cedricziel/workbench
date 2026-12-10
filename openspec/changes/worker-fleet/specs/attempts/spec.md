# Spec Delta

## ADDED Requirements

### Requirement: Control plane validates worker stage reports

The control plane SHALL own the authoritative attempt stage and log history. It SHALL accept reports only from the current lease owner and append accepted transitions with a server timestamp. Workers SHALL NOT write attempt rows directly.

#### Scenario: Accepted report updates the attempt

- **WHEN** the current lease owner reports a legal stage transition and log entry
- **THEN** the control plane stores the stage and appends the log with its own timestamp
- **AND** attempt reads return the accepted update

#### Scenario: Report after lease expiry is rejected

- **WHEN** a worker reports a transition after its lease has expired or been replaced
- **THEN** the control plane returns `409`
- **AND** the attempt's stage, logs, and result remain unchanged

### Requirement: Worker outputs resume from durable attempt artifacts

The control plane SHALL persist accepted generated source and build artifacts by attempt id and digest. A resumed worker SHALL receive the latest accepted artifact and checkpoint. The control plane SHALL commit generated source through the Repository port and pass the build artifact to the Deployer port.

#### Scenario: Worker resumes from generated source

- **WHEN** a lease expires after generated source has been accepted
- **THEN** a later worker receives that source artifact
- **AND** resumes at building without rerunning generation

#### Scenario: Deployment stages from a transferred build artifact

- **WHEN** the worker completes building and uploads a valid build artifact
- **THEN** the control plane stages deployment from the stored artifact
- **AND** the worker does not need access to the deployment directory

#### Scenario: Gate checkpoint resumes after worker release

- **WHEN** an attempt pauses at a workflow gate after a candidate is staged
- **THEN** the attempt retains its durable checkpoint and staged artifact
- **AND** approval resumes after a later worker lease without repeating prior stages

### Requirement: Local execution uses the worker API

The local and test execution path SHALL use an in-process worker that calls the same authenticated HTTP worker API as a remote worker. The API contract SHALL not depend on running a separate host or process.

#### Scenario: Single-binary local execution

- **WHEN** the factory starts in local or development mode with in-process workers enabled
- **THEN** queued attempts complete through HTTP lease and report operations
- **AND** the server and worker require no extra host

#### Scenario: HTTP worker API contract is exercised in CI

- **WHEN** CI runs the worker integration test
- **THEN** an in-process worker leases and reports an attempt through the actual HTTP routes
- **AND** the test requires no external worker host
