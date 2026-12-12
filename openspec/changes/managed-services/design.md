# Design

## Context

The planned `oci-build-and-deploy` change defines `workbench.app.toml`, a container `Deployer`, attempt-scoped previews, and deny-by-default runtime egress. It explicitly leaves service access to this change. `Factory` owns the pipeline; workers receive no database or customer-secret credentials. The factory design already names `ServiceProvisioner` and `SecretStore` as ports.

See [proposal.md](proposal.md) for the goal and the spec deltas for behavior.

## Goals / Non-Goals

**Goals:**

- Make service provisioning idempotent and independent of a provider API.
- Keep production data stable across deployments and isolate preview data.
- Keep all service and customer credentials outside agents, build sandboxes, and persistent attempt output.
- Let the runtime reach only the services declared by that app.

**Non-Goals:**

- Backups, point-in-time recovery, or cross-provider data migration.
- Arbitrary network egress, additional service types, or per-service sizing controls.
- Running the factory itself through its generated-app service adapters.
- A TrueNAS-specific provisioning contract.

## Decisions

### Extend the OCI app spec with named service references

Add named `postgres` and `object-storage` entries under `services`, plus named secret references under `secrets`. Keep each declaration small: a service name and kind, or a secret name and explicit `org` or `project` scope. Names are unique within each list and map to stable environment variable names such as `WORKBENCH_SERVICE_DATABASE_DATABASE_URL` and `WORKBENCH_SERVICE_UPLOADS_BUCKET`. Reject unknown kinds, invalid names, duplicates, and unsupported fields before any provider call.

Bound app declarations to 8 services and 32 secret references. Service names are at most 32 bytes and may use lowercase letters, digits, and one separator style (`-` or `_`), without doubled or trailing separators. The combined count of user environment variables, generated service bindings, and secret bindings is at most 64.

One app may declare several named services. The first adapter supports Postgres and S3-compatible object storage only. The existing app spec owns the contract; do not infer dependencies from source code or add a second manifest.

**Rejected:** Allow arbitrary key/value environment data in the app spec. Generated code could then supply credentials or runtime policy. Infer services from libraries or imports. Static analysis cannot prove which resources an app needs.

### Keep provisioning behind `ServiceProvisioner`

Add a core port that receives the project id, environment identity, and typed service declarations and returns resource identities, connection bindings, and exact network destinations. Add a separate deprovision operation. `Factory` is the only caller. The deployer receives the runtime environment and network policy; it does not choose providers. HTTP and MCP surfaces never call adapters directly.

Use service declarations shaped as `[{ name = "database", kind = "postgres" }, { name = "uploads", kind = "object-storage" }]` and secret references shaped as `[{ name = "PAYMENTS_KEY", scope = "project" }]`. Secret routes are `PUT` and `DELETE /api/orgs/:org_id/secrets/:name`, `GET /api/orgs/:org_id/secrets`, `PUT` and `DELETE /api/projects/:id/secrets/:name`, and `GET /api/projects/:id/secrets`. A write accepts the plaintext value once; its response returns metadata only.

Use a deterministic identity for each binding: project, environment, service name, and kind. Persist an intent before provider side effects and persist the resource identity and encrypted connection data after success. Provider operations must be idempotent so startup recovery or a retry reuses resources. A partial production provision stays recorded for retry rather than deleting persistent data. A failed preview provision is eligible for cleanup with its attempt.

**Rejected:** Provision directly from the container `Deployer`. That hides provider work from `Factory` and makes local fakes and lifecycle policy harder to test. Give workers provider credentials. Workers need only source and build inputs; deployment remains control-plane-owned.

### Give production and preview different resource lifetimes

Use one shared Postgres server with a database and role for each project and environment binding. Production uses one stable database and role per project and service name. Each preview attempt gets its own database and role. Use one S3 bucket per project and environment binding, with a policy-limited key for that bucket. Each preview attempt gets its own bucket and key. Never copy production data into a preview.

Keep production bindings across app deployments. Delete preview databases, buckets, credentials, and network rules when the matching preview expires or is discarded. Use the `oci-build-and-deploy` preview lifetime, 24 hours by default. Per-attempt isolation costs more resources than shared preview schemas or prefixes, but prevents one preview from reading or damaging another preview's data and keeps cleanup tied to one attempt.

**Rejected:** Share one preview database schema or object prefix across attempts. A credential or path error could cross preview boundaries. Copy production state into previews. That duplicates potentially sensitive data and introduces a snapshot contract. Keep previews indefinitely. That consumes capacity without an owner.

### Use a generic S3-compatible adapter and keep hive as a candidate

Configure the Postgres service adapter with a dedicated administrative connection string, separate from `WORKBENCH_DATABASE_URL`. Configure S3 with an endpoint, region, bucket prefix, and provisioning credentials. The adapter provisions a bucket and a scoped application key; it returns endpoint and bucket details but not provisioning credentials. Keep all adapter configuration in environment-backed server configuration and redact it from `Debug`, logs, and telemetry.

Use `WORKBENCH_MANAGED_SERVICES_POSTGRES_ADMIN_URL` for the Postgres adapter. Use `WORKBENCH_MANAGED_SERVICES_S3_ENDPOINT`, `WORKBENCH_MANAGED_SERVICES_S3_REGION`, `WORKBENCH_MANAGED_SERVICES_S3_BUCKET_PREFIX`, `WORKBENCH_MANAGED_SERVICES_S3_ACCESS_KEY_ID`, and `WORKBENCH_MANAGED_SERVICES_S3_SECRET_ACCESS_KEY` for S3 provisioning. Keep `WORKBENCH_SECRET_ENCRYPTION_KEY` and `WORKBENCH_MANAGED_SERVICES_RETENTION_DAYS` as the secret-key and retention settings.

TrueNAS on hive has an S3-compatible endpoint and is the first deployment candidate. Do not hardcode hive, TrueNAS APIs, or its endpoint into core. The generic adapter accepts any compatible endpoint. Operators must provide credentials and endpoint configuration before enabling it. Gate tests against a real S3-compatible endpoint behind explicit integration-test configuration.

**Rejected:** Make TrueNAS the `ServiceProvisioner` port. That would make other S3-compatible stores require a core change. Reuse Workbench's own database URL as the service Postgres administrator. Separate credentials keep customer databases outside the factory's persistence boundary.

### Encrypt service bindings and customer secrets with one configured key

Add a `SecretStore` port for writes, metadata listing, deletion, and deployment-time resolution. Store org and project secrets under separate scope identities. App declarations choose a scope explicitly; a missing project secret does not fall back to an org secret with the same name. An org-scoped secret is available only to apps that explicitly declare that org and name.

Use XChaCha20-Poly1305 with a random nonce and versioned ciphertext envelope. Read a 32-byte base64 key from `WORKBENCH_SECRET_ENCRYPTION_KEY`. Bind ciphertext to its scope id and secret or service-binding name as associated data, so ciphertext cannot be moved between records. Encrypt provider-generated Postgres and S3 credentials as well as customer secret values. Never store plaintext credentials in the database.

Resolve values only after the factory validates the app spec and immediately before runtime staging. Pass values to the deployer through an in-memory runtime config. Do not serialize them into attempts, build archives, source files, command output, span attributes, or customer-facing logs. If a candidate fails, wipe temporary buffers where practical and retain no error payload containing a value.

HTTP supports secret writes and metadata listing, but never returns secret values. MCP has no secret operations. Do not add a generic secret-read operation to `Factory`; provide only the deployment-specific resolution path. Require a valid encryption key whenever service bindings or secrets are enabled. The single configured key is a v1 choice; rotation requires re-encrypting all records before replacing the key.

**Rejected:** Store plaintext in the factory database. Database access would then reveal customer credentials. Put secrets in the app spec or repository. Those files are agent-controlled and versioned. Let API reads return values after a write. That turns a write-only API into a credential retrieval path. Use implicit project-over-org fallback. That makes app behavior depend on hidden scope precedence.

### Send exact service destinations to the runtime network policy

Keep app egress denied by default as required by the OCI deployment plan. For each binding, return only the service endpoint and required port to the deployer. The runtime network policy permits that deployment to reach those destinations and no other destinations. Do not add DNS-wide or subnet-wide grants when a service endpoint can be pinned more narrowly. Sandboxes retain their separate build and agent egress policies and never receive service rules.

**Rejected:** Allow all traffic to the database or S3 subnet. That can expose other tenants' resources on a shared host. Route app service traffic through the factory control plane. That adds a new data path and puts service availability on the request path.

### Retain deleted-project resources for 30 days, without promising backups

When a project is deleted, stop its deployments and mark its production service bindings for deletion after 30 days. A periodic control-plane cleanup task calls the idempotent provider deprovision operation when the retention deadline passes. Store deletion state and retry failures. Make the grace period configurable with `WORKBENCH_MANAGED_SERVICES_RETENTION_DAYS`.

Do not add automated database or object-store backups in this change. The 30-day grace period allows an operator to recover a project before permanent deletion, but it is not a backup or point-in-time restore guarantee. Document this limit and keep backup policy as a deployment decision.

**Rejected:** Delete production resources immediately with the project row. A mistaken delete would destroy customer data without a recovery window. Promise backups without an adapter contract and restore tests. The first generic providers cannot guarantee one common backup format.

### Keep CI independent of real service credentials

Test `Factory`, API routes, and runtime binding behavior with fakes that record provision, resolution, network-policy, and deprovision calls. Run Postgres adapter integration tests against a local Postgres service in CI. Require an explicit endpoint and opt-in flag for real S3 integration tests. Ordinary CI must not need hive, production credentials, or an S3 account.

## Resolved Defaults

| Decision | Default |
| --- | --- |
| Service types | Postgres and S3-compatible object storage |
| Service declaration | Named entries in `workbench.app.toml`; reject invalid declarations before provisioning |
| Production Postgres | Shared server; one database and role per project and service name |
| Production object storage | One bucket per project and service name; one bucket-scoped application key |
| Preview isolation | New database, role, bucket, and key per attempt; no production data copy |
| Preview retention | 24 hours, matching `oci-build-and-deploy` |
| Production lifetime | Stable across deployments; deprovision 30 days after project deletion |
| S3 provider | Generic S3-compatible endpoint; TrueNAS on hive is the initial candidate |
| Runtime egress | Deny by default; allow only declared endpoints and ports |
| Secret scope | Explicit `org` or `project`; no implicit fallback |
| Secret API | Authenticated HTTP writes and metadata only; no secret values and no MCP operations |
| Encryption | XChaCha20-Poly1305 with a configured 32-byte key and scope-bound associated data |
| Backups | Automated backups and restore are out of scope; no backup guarantee |
| Tests | Fakes in normal tests, local Postgres in CI, real S3 only by opt-in |

## Open Questions

These questions do not block implementation. The defaults above define the first contract.

- Should the operator use hive's TrueNAS S3 service for the first deployment, or configure another S3-compatible endpoint?
- Is a 30-day deletion grace period sufficient for production data?
- Should the factory add a backup and restore contract before managed services are enabled for production workloads?
- Should org-scoped secrets later require an explicit project grant in addition to an app's declared reference?
- Should production run the admin URL as a dedicated role with only `CREATEDB` and `CREATEROLE`, or as a superuser? The adapter accepts either; termination of sessions owned by other roles may require elevated PostgreSQL privileges.
- Key rotation is out of scope for v1. Operators must retain the configured key for the lifetime of encrypted rows; replacing it requires an offline re-encryption procedure before managed services can start again.

## Risks / Trade-offs

- **Provider credentials can grant access beyond one app.** Keep administrative credentials in server configuration and issue bucket- or database-scoped runtime credentials.
- **A service binding can be provisioned twice after a crash.** Use deterministic identities, provider idempotency, and persisted provisioning intent before external calls.
- **Credential values can leak through an error or debug field.** Sanitize provider errors and test logs, telemetry, attempt records, and HTTP responses with sentinel values.
- **Network policy can allow too much or block a valid endpoint.** Return exact destinations from the provisioner and test both allowed service traffic and denied undeclared traffic.
- **The single encryption key has no online rotation path.** Version envelopes and document that operators must re-encrypt all stored values before replacing the key.
- **The retention window is not a backup.** State that clearly in operator documentation and keep production backup policy visible as an open deployment question.
