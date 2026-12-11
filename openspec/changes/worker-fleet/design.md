# Design

## Context

`Store::claim_next_attempt` currently moves a queued attempt to `specifying` in Postgres. `Factory::run_attempt` then runs all adapters in the server process. Startup recovery fails attempts in active stages, while `awaiting_*` attempts remain stored with their gate checkpoint. The partial unique index reserves one attempt per project.

The current repository adapter can access Forgejo credentials, and `LocalDeployer` stores staged output under the control-plane data directory. Workers therefore cannot run the current `Factory` unchanged. The control plane must prepare source inputs, accept worker outputs, commit repository changes, and deploy artifacts itself.

See proposal.md for the motivation and the spec deltas for the external behavior.

## Goals / Non-Goals

**Goals:**

- Keep Postgres, queue state, attempt records, repository credentials, and deployment activation under control-plane ownership.
- Run sandbox and build adapters on a worker host without database or Forgejo credentials.
- Fence stale workers and resume only from outputs the control plane has accepted.
- Preserve gate decisions and checkpoints while workers are free to take other work.
- Keep one-binary local development and CI through an in-process worker using HTTP.

**Non-Goals:**

- Scheduling by worker capabilities, GPU, region, or tenant.
- Multiple active control-plane nodes with shared artifact storage.
- Moving repository commits, production activation, or customer secrets to workers.
- Automatic worker provisioning or placement on a specific machine.

## Decisions

### Keep the queue and lease authority in the control plane

The control plane owns the queue, lease records, token hashes, checkpoints, and accepted artifacts. A worker API request performs a conditional lease transaction in the same Postgres store as attempt state. The API returns a lease id, monotonically increasing fencing value, expiry, attempt input, and the most recent accepted artifact checkpoint. Every heartbeat, report, artifact operation, and release checks the worker id, lease id, fencing value, and expiry.

During the lease-persistence slice, the legacy in-process dispatcher and worker lease claims are separate execution modes. They share the lease advisory lock so they cannot claim concurrently; wiring a process to both modes is unsupported until the worker API replaces the legacy dispatcher. The legacy claim path does not apply the worker concurrency limit.

Do not give workers database credentials or add a second queue. A separate broker would duplicate queue ownership and make project ordering and workflow-gate state harder to enforce.

### Use worker-specific tokens and operator group authorization

Issue a random high-entropy bearer token for each worker. Return it once and store its SHA-256 hash. Put worker authentication on `/api/workers/v1/*`; reject person API tokens and session cookies there. Worker credential management uses operator-only routes and an OIDC group configured by `WORKBENCH_OPERATOR_GROUP`. If the group is unset, no HTTP identity can manage workers. Local development can still use the in-process worker's generated local credential.

The default follows the existing identity model, which carries IdP groups but has no global operator database role. Do not treat org owners or admins as global operators. Do not use a shared fleet token: per-worker tokens make revocation and audit attribution precise.

Expose worker APIs at `POST /api/workers/v1/leases`, `POST /api/workers/v1/leases/{lease_id}/heartbeat`, `POST /api/workers/v1/leases/{lease_id}/reports`, `GET` and `PUT /api/workers/v1/leases/{lease_id}/artifacts/{kind}`, and `DELETE /api/workers/v1/leases/{lease_id}`. Only worker tokens authenticate these routes. Use `GET` and `POST /api/operators/workers` to list and create worker identities. Use `POST /api/operators/workers/{worker_id}/tokens` to issue another token and `DELETE /api/operators/workers/{worker_id}/tokens/{token_id}` to revoke one. Operator routes require the configured IdP group.

### Use a lease with a 90-second TTL and 20-second heartbeat

New leases expire 90 seconds after issue. Workers heartbeat every 20 seconds. The API rejects a heartbeat after expiry even if no replacement worker has claimed the attempt. A periodic control-plane sweep runs every 10 seconds and before each lease claim, recovers expired leases, and advances the fencing value on the next lease.

Use `WORKBENCH_WORKER_LEASE_TTL_SECS`, `WORKBENCH_WORKER_HEARTBEAT_SECS`, and `WORKBENCH_WORKER_RECOVERY_SECS` for these settings. Reject invalid or non-positive values at startup.

This gives a worker time to survive brief pauses while bounding how long an abandoned attempt occupies capacity. Lease TTL and heartbeat interval are configuration values; the defaults are 90 and 20 seconds.

### Retry only stages with a durable input boundary

`specifying`, `generating`, and `building` can be retried from the last accepted checkpoint. If source output has not been accepted, generation restarts from the control-plane source snapshot. If generated source has been accepted, the next worker starts at building. If build output has been accepted, the control plane takes over deployment without another worker run.

The control plane owns `deploying`, including `Deployer::stage` and activation. A control-plane restart during deployment keeps the existing fail-on-restart behavior unless a persisted checkpoint proves the stage completed. Never repeat an activation with an unknown outcome. A worker lease expires only during worker-owned stages.

The `awaiting_*` states have no worker lease. Gate approval returns the attempt to `queued` with its checkpoint. The next lease resumes at the saved stage, so a person can review for hours without consuming a worker slot or concurrency capacity.

### Transfer source and build output through attempt-scoped archives

The control plane uses its Repository adapter to create an attempt source snapshot without `.git` metadata or Forgejo credentials. The worker downloads the snapshot through its lease. It runs the sandbox and builder locally, then uploads generated source and build output as separate archives with SHA-256 digests. Until task group 5 adds artifact writes, lease acquisition and expiry recovery ignore artifact metadata and resume only from the saved stage checkpoint.

The control plane accepts only current-lease uploads, validates compressed and expanded size, rejects absolute paths, `..` path components, and symlinks, and stores accepted archives under the configured data directory. Set the default maximum archive size to 512 MiB. The control plane applies generated source to its own checkout and commits through the Repository port. It restores build output into a temporary local artifact directory and passes that directory to the existing Deployer port. `LocalDeployer` therefore continues to serve from control-plane-owned files.

Configure the archive limit with `WORKBENCH_ARTIFACT_MAX_BYTES` and retention with `WORKBENCH_ARTIFACT_RETENTION_DAYS`.

Keep accepted source and build archives while an attempt is active or awaiting a gate. Delete them 30 days after a terminal attempt by default. Make the retention period and size limit configurable. Do not use object storage in this slice; one control-plane data directory is the current deployment model.

Do not send Forgejo credentials, database credentials, or customer secrets in the source snapshot or lease response. A worker needs only its worker token and the attempt-scoped source bundle.

### Keep the local worker on the same HTTP contract

Add a worker mode to the existing executable and an in-process mode for development. The in-process worker uses an HTTP client against the server's bound loopback address and the same per-worker token path as a remote process. It may share a process and configuration, but it does not call `Store`, `Repository`, `Factory::run_attempt`, or other control-plane methods directly.

Tests start an ephemeral HTTP listener and run the worker against actual Axum routes. This verifies authentication, lease ownership, serialization, serialization boundaries, artifact limits, and report behavior without a second host. Keep a single-binary local default so the walking skeleton still completes an attempt without separate infrastructure.

### Correlate telemetry across lease and report calls

The control plane creates or continues an attempt trace and returns W3C trace context with a lease. The worker continues that trace and creates stage spans with attempt id and worker id. Reports carry the active trace context, and the control plane starts result-processing spans from it. The default worker service name is `workbench-worker`.

Keep customer-visible attempt logs curated and persisted by the control plane. Do not put bearer tokens, raw artifacts, or database credentials in worker telemetry.

## Resolved Defaults

| Decision | Default |
| --- | --- |
| Worker identity | One named record and token per worker process; tokens are independently revocable. |
| Worker credential issuer | An authenticated identity in the configured `WORKBENCH_OPERATOR_GROUP`; no group means no HTTP issuer. |
| Lease lifetime | 90 seconds, with a 20-second heartbeat and a 10-second recovery sweep. |
| Stale lease writes | Reject with `409`; fencing values prevent an old worker from changing accepted state. |
| Expired worker stage | Requeue `specifying`, `generating`, and `building` from the last accepted checkpoint. Control-plane deployment failures retain current fail-on-restart behavior. |
| Gate wait | Release the worker lease, keep the project reserved, and resume the saved checkpoint after `proceed`. |
| Worker data | Attempt-scoped source and output archives; no DB, Forgejo, or customer-secret credentials. |
| Archive handling | SHA-256 digest, path and symlink validation, 512 MiB default limit, 30-day terminal retention. |
| Deployment | Control plane restores build output and calls its configured `Deployer`; staged output remains on its data directory for gates. |
| Local and CI execution | In-process worker over the real HTTP API; no extra host or database access from the worker. |
| Worker selection | Homogeneous workers; the queue leases to any available worker. |

## Rejected Alternatives

- **Give workers direct database access.** This bypasses the worker API, exposes all tenant data and queue state, and makes lease fencing unenforceable at one boundary.
- **Use an external broker as the queue.** This would split queue ownership from attempt state and complicate ordering, per-project exclusion, and gate resume.
- **Keep an in-process execution fallback that calls `Factory::run_attempt`.** It would leave two execution paths and let local tests pass while remote API behavior breaks.
- **Run repository and deployment adapters on workers.** This would require Forgejo credentials on worker hosts and would break the local deployer's control-plane filesystem assumptions.
- **Use a shared fleet token.** Revoking one compromised worker would stop the whole fleet, and reports would not identify their source.
- **Retry every expired stage.** Deployment activation can have an unknown external outcome. Repeating it can publish twice or replace a later result.

## Risks / Trade-offs

- **Worker hosts receive customer source code** → Treat worker hosts as trusted infrastructure, limit credentials to one worker, and send no forge or customer secrets.
- **Accepted archives consume control-plane disk** → Enforce compressed and expanded limits, track size, and remove terminal attempt artifacts after the configured retention period.
- **A worker can lose its lease during a long sandbox operation** → Heartbeat independently of stage progress and reject output after lease expiry; the worker must stop when a heartbeat fails.
- **A process can fail between a side effect and its report** → Commit repository writes and deployment stages on the control plane with attempt-specific idempotency; fail ambiguous control-plane deployment recovery rather than repeat it.
- **The in-process HTTP worker needs the bound server address** → Start it only after the listener binds, and test with an ephemeral loopback listener.
- **The local deployer still depends on one control-plane filesystem** → This change supports one active control plane. Shared storage or portable deployment targets need a later design.

## Migration Plan

Use the fresh-database upgrade path. Add worker and lease tables and artifact metadata directly to the schema. Do not migrate active execution rows or retain a direct-dispatch compatibility path. Stop old server processes before starting the new control plane. Queued attempts remain queued; active attempts from the old version follow current restart recovery and fail. Keep the existing deployment data directory available to the new control plane.

## Open Questions for the User

These questions do not block the first implementation slice. The recorded defaults keep the API and data model independent of their answers.

- Should production workers ship as a separate image or as a `workbench worker` mode of the same image? **Default:** same image with a worker mode; split packaging later if deployment needs it.
- Which Linux host should run the first production worker? **Default:** any operator-managed Linux host with the required sandbox runtime; host provisioning stays outside this change.
- Is 30 days the right terminal artifact retention period? **Default:** 30 days, configurable before deployment.
