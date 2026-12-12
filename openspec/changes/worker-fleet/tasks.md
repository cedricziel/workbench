# Tasks

Each group is one reviewable PR and must stay below 500 changed lines. If a group's implementation exceeds that limit, split it before opening the PR. Merge groups in order because each depends on the earlier contract.

## 1. Lease persistence and recovery (PR 1)

- [x] 1.1 Add lease and worker identity domain types plus Store operations; verify unit tests cover lease ownership, expiry, fencing values, and release.
- [x] 1.2 Add fresh-schema worker, token-hash, lease, and artifact metadata tables and indexes; verify schema creation and rerun tests.
- [x] 1.3 Implement atomic lease acquisition, heartbeat, report authorization, release, and expiry recovery in PostgresStore; verify concurrent claims produce one lease and stale fencing values fail.
- [x] 1.4 Preserve per-project FIFO, one active attempt per project, global concurrency, and gate reservations in lease queries; verify multi-worker and gate-wait store tests.

## 2. Worker token management (PR 2)

- [ ] 2.1 Add `WORKBENCH_OPERATOR_GROUP` parsing and validation; verify startup rejects an empty configured group and unit tests resolve operator identities from IdP groups.
- [ ] 2.2 Add high-entropy worker token issue, hash-only storage, listing, and revocation; verify raw tokens appear only in the issue response and revoked tokens fail authentication.
- [ ] 2.3 Add operator-only worker management routes; verify non-operators receive `404`, worker records omit hashes, and person API tokens cannot manage workers.
- [ ] 2.4 Document operator group setup and worker-token issuance in `README.md`; verify every documented environment variable matches the parser.

## 3. Worker HTTP API (PR 3)

- [x] 3.1 Add worker-token authentication for `/api/workers/v1/*`; verify worker tokens are isolated from person API, MCP, and session authentication.
- [x] 3.2 Implement lease, heartbeat, report, artifact, and release routes; verify request and response schemas, status codes, and OpenAPI output.
- [x] 3.3 Enforce lease id, worker id, fencing value, expiry, and legal stage transitions on every mutation; verify foreign, expired, stale, and invalid reports return `409` without changing the attempt, and store reports append logs transactionally.
- [x] 3.4 Document the worker API contract and route payloads; verify the examples match generated OpenAPI component schemas.

## 4. Worker runtime and local HTTP execution (PR 4)

- [ ] 4.1 Add the remote worker HTTP client and worker loop with independent heartbeats; verify client tests cover empty queues, lease loss, shutdown, and retryable HTTP failures.
- [ ] 4.2 Run the worker's sandbox and builder adapters from attempt-scoped inputs; verify adapter tests run without database or Forgejo configuration.
- [ ] 4.3 Add the `workbench worker` process mode and the in-process local worker; verify local mode calls the bound HTTP routes and does not call `Factory::run_attempt` or Store methods directly.
- [ ] 4.4 Add an HTTP integration test that leases an attempt, reports a stage, and releases it through Axum; verify CI runs it with an ephemeral listener and no extra host.
- [ ] 4.5 Document local single-binary mode and remote worker startup; verify the commands match the executable configuration.

## 5. Attempt archive transfer and adapter handoff (PR 5)

- Lease acquisition and expiry recovery stay artifact-agnostic until this group adds artifact writes. Metadata-only rows from group 3 are not accepted artifacts; group 5 must replace this placeholder behavior with validated archive storage.
- [ ] 5.1 Add control-plane source snapshot creation without `.git` metadata or Forgejo credentials; verify snapshots contain the attempt input and exclude repository authentication data.
- [ ] 5.2 Add generated-source and build archive uploads with SHA-256 checks, compressed and expanded size limits, and path and symlink rejection; verify valid and malicious archive tests.
- [ ] 5.3 Persist accepted archives by attempt and digest, restore generated source into the control-plane checkout, and commit through Repository; verify an adapter boundary test confirms workers never push to Forgejo.
- [ ] 5.4 Restore build output into a temporary Artifact directory and invoke the control-plane Deployer; verify LocalDeployer stages and serves output after the worker releases its lease.
- [ ] 5.5 Add terminal artifact retention cleanup with configurable size and retention limits; verify active and gate-waiting artifacts survive and terminal artifacts expire on schedule.
- [ ] 5.6 Document artifact limits, data-directory usage, and cleanup behavior; verify defaults and environment variable names match configuration.

## 6. Factory pipeline, retries, and gate continuation (PR 6)

- [ ] 6.1 Split worker-owned sandbox and build work from control-plane repository and deployment work; verify Factory tests show workers cannot access repository credentials or invoke deployment adapters.
- [ ] 6.2 Persist accepted stage checkpoints and make `specifying`, `generating`, and `building` resume from the last accepted input; verify each expired-stage test resumes at the expected stage.
- [ ] 6.3 Keep deployment in the control plane and fail ambiguous deployment recovery without repeating activation; verify crash-window tests preserve the current fail-on-restart behavior.
- [ ] 6.4 Release leases at gate waits and resume approved attempts from their stored checkpoint; verify spec and staged-deployment gate tests do not repeat completed stages.
- [ ] 6.5 Replace startup-wide active-attempt failure with lease-aware recovery while preserving gate waits; verify restart tests for queued, expired, active, and awaiting attempts.
- [ ] 6.6 Update `docs/architecture.md` with the control-plane and worker flow; verify its stage and ownership description matches the implementation.

## 7. Telemetry, deployment, and integration checks (PR 7)

- [ ] 7.1 Configure worker OpenTelemetry resources and propagate W3C context through lease and report operations; verify telemetry tests correlate server, worker, and result-processing spans and omit credentials.
- [ ] 7.2 Update the TrueNAS/server deployment configuration for control-plane worker mode and document remote worker settings; verify compose validation and configuration tests pass without starting a remote host.
- [ ] 7.3 Add the worker API and remote-worker path to the verify skill; verify the smoke flow uses an in-process worker and the documented endpoints.
- [ ] 7.4 Run `openspec validate worker-fleet --strict` and the focused Rust/API tests from the changed groups; record the exact commands and outcomes in the PR.

## Workflow follow-up

- Archive `worker-fleet` after all implementation PRs are reviewed and merged. Verify `openspec status --change worker-fleet` and the archived specs after archive.
