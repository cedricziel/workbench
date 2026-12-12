# Tasks

Each group is one reviewable PR. Keep each PR below 500 changed lines; split a group if its implementation exceeds that limit. Land each group's tests and documentation with that group.

## 1. PR 1: App declarations and ports

- [x] 1.1 Add typed Postgres, object-storage, secret-reference, and environment-binding models to the app spec; verify valid and invalid TOML fixtures in core tests.
- [x] 1.2 Add `ServiceProvisioner` and deployment-specific `SecretStore` ports with project, environment, and attempt identities; verify fake adapters cover idempotent provision, resolve, and deprovision calls.
- [x] 1.3 Add validation for unsupported kinds, duplicate names, invalid scopes, and generated environment variable names; verify validation fails before any fake provider call.
- [x] 1.4 Document the app-spec service and secret declaration examples; verify examples match the parser fixtures.

## 2. PR 2: Persistence and encryption

- [x] 2.1 Add fresh-schema tables for scoped service bindings, encrypted binding credentials, secrets, and deletion state; verify store tests cover tenant and environment isolation.
- [x] 2.2 Implement authenticated encryption with a 32-byte configured key, random nonce, versioned envelope, and scope-bound associated data; verify round-trip, tamper, wrong-scope, and missing-key tests.
- [x] 2.3 Add secret writes, metadata listing, deletion, and deployment-only resolution to the store boundary; verify sentinel plaintext never appears in stored rows or debug output.
- [x] 2.4 Document key configuration and the no-rotation v1 limit; verify the documented key format matches configuration validation.

## 3. PR 3: Shared Postgres adapter

- [ ] 3.1 Add the shared-Postgres `ServiceProvisioner` adapter using a dedicated admin URL and database plus role per project, environment, and service; verify fake-client tests cover idempotence and cleanup.
- [ ] 3.2 Create databases and least-privilege roles with generated credentials and encrypted persisted bindings; verify generated credentials cannot access another binding's database.
- [ ] 3.3 Add local-Postgres adapter integration coverage to CI for provision, reuse, credential stability, isolation, and deprovision; verify ordinary CI does not need a remote database.
- [ ] 3.4 Document Postgres endpoint and admin credential configuration; verify startup rejects incomplete settings without logging credential values.

## 4. PR 4: S3-compatible adapter

- [ ] 4.1 Add an S3-compatible adapter configured by endpoint, region, bucket prefix, and provisioning credentials; verify fake API tests cover bucket creation and idempotent reuse.
- [ ] 4.2 Create one bucket per project and environment binding and issue a key scoped to that bucket; verify tests deny access to another bucket.
- [ ] 4.3 Add an opt-in real S3 integration test requiring an explicit endpoint and flag; verify the default test suite skips it without credentials.
- [ ] 4.4 Document generic S3 configuration and TrueNAS on hive as a candidate only; verify no provider hostname or credentials are hardcoded.

## 5. PR 5: HTTP secret management

- [ ] 5.1 Add authenticated HTTP operations to write, list metadata for, and delete org- and project-scoped secrets; verify membership checks and foreign-org `404` tests.
- [ ] 5.2 Keep write responses and metadata listings value-free and omit all secret operations from MCP; verify OpenAPI and exact MCP inventory tests.
- [ ] 5.3 Add redaction coverage for request errors, server logs, and telemetry using sentinel values; verify no response or captured event contains a sentinel.
- [ ] 5.4 Document secret scope, write-only behavior, routes, and access rules; verify examples contain only placeholder values.

## 6. PR 6: Deployment bindings and network policy

- [ ] 6.1 Provision declared services and resolve secrets in `Factory` before candidate staging; verify fake-adapter tests assert order and keep the active deployment on preparation failure.
- [ ] 6.2 Pass only the candidate's runtime environment and exact service endpoints to the `Deployer`; verify deployment tests assert no undeclared bindings are present.
- [ ] 6.3 Apply per-deployment egress rules for declared service endpoints while preserving deny-by-default policy; verify allowed database and S3 traffic plus denied undeclared, control-plane, and worker destinations.
- [ ] 6.4 Sanitize provider errors and all attempt outputs; verify logs, traces, metrics, and attempt records contain no credential sentinels.
- [ ] 6.5 Document service environment names, runtime egress behavior, and configuration; verify the OCI deployment plan's no-service-egress baseline remains intact until a binding exists.

## 7. PR 7: Preview and project deletion lifecycle

- [ ] 7.1 Create isolated preview databases, roles, buckets, and keys per attempt and remove them when the preview expires or is discarded; verify two previews cannot share a resource.
- [ ] 7.2 Schedule production deprovision 30 days after project deletion and make cleanup retryable after restart; verify resources remain during grace and are removed after the deadline.
- [ ] 7.3 Remove credentials and network allowances when a resource is deprovisioned; verify repeated cleanup is idempotent and does not affect another project.
- [ ] 7.4 Document the 30-day default, configuration, and absence of automated backups; verify operator docs do not imply backup or restore guarantees.
- [ ] 7.5 Add an end-to-end fake-service deployment smoke test; verify production reuse, preview isolation, secret omission, and egress restrictions in one pipeline run.
- [ ] 7.6 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `openspec validate managed-services --strict`; verify all commands pass and real S3 tests remain opt-in.
