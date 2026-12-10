# Proposal

## Why

Attempt execution currently runs inside the control-plane server, so sandbox placement, worker failures, and server scaling share one process boundary. Moving execution to workers lets the factory run sandboxes on worker hosts while keeping the queue, attempt history, and policy under control-plane ownership.

## What Changes

- Add an authenticated worker API for leasing attempts, heartbeats, stage and log reports, result and artifact transfer, and lease release.
- Store lease ownership and expiry with the control-plane queue, preserve one running attempt per project, and recover expired leases according to the last durable checkpoint.
- Add operator-issued, per-worker bearer tokens that are stored as hashes and can be revoked.
- Run sandbox and build adapters on workers. Keep repository credentials, database access, and deployment activation on the control plane.
- Keep an in-process worker for local development and tests. It uses the same HTTP API as a remote worker.
- Preserve workflow-gate decisions and checkpoints while no worker holds a lease.
- **BREAKING**: Replace direct process-local dispatch with the worker lease contract. Attempt stages, public attempt responses, and the control-plane queue remain authoritative.

## Capabilities

### New Capabilities

- `worker-fleet`: Authenticated workers lease attempts and report progress and results over the worker API.

### Modified Capabilities

- `attempt-queue`: The control plane owns durable leases, lease expiry recovery, concurrency, and per-project ordering.
- `attempts`: Workers report legal stage transitions and transfer attempt outputs; gate checkpoints resume without rerunning completed stages.
- `authentication`: Operators issue and revoke worker tokens; the server stores only token hashes.
- `observability`: Worker and control-plane activity uses correlated attempt telemetry and worker identity.

## Impact

- **Code**: `workbench-core` queue ports, lease domain, factory execution boundary, and reports; server worker routes and operator token management; adapter worker runtime, sandbox execution, and artifact transfer; configuration and deployment docs.
- **Data**: Fresh-schema lease and worker-token records; no compatibility migration or dual reads.
- **Security**: Workers receive only attempt-scoped inputs and API access. They never receive database credentials or control-plane repository credentials. Sandbox execution stays on the worker host.
- **Tests**: CI runs an in-process worker against the actual HTTP API with no extra host.
