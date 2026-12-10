# Proposal

## Why

Generated apps can declare service needs, but the factory has no contract for creating those resources, handing credentials to a runtime, or removing them safely. This change gives deployed apps persistent databases, object storage, and named secrets while keeping service credentials out of agents and build sandboxes.

## What Changes

- Extend the versioned app spec with typed Postgres, S3-compatible object-storage, and secret references.
- Add `ServiceProvisioner` and `SecretStore` ports. Provision bindings per project and environment, retain production data across deployments, and dispose of previews and deleted-project resources on a defined schedule.
- Resolve secrets only during deployment, inject service bindings into the app container, and allow runtime egress only to declared service endpoints.
- Add authenticated, write-only HTTP secret operations for org and project scopes. Never expose secret values through HTTP reads, MCP, logs, telemetry, agent sandboxes, or build sandboxes.
- Add a shared-Postgres adapter and a generic S3-compatible adapter configured through environment variables. Keep real S3 integration tests opt-in.

## Capabilities

### New Capabilities

- `managed-services`: App service declarations, resource provisioning, environment bindings, runtime network access, and resource lifecycle.
- `secret-store`: Encrypted org and project secrets, HTTP write operations, and deployment-time resolution.

### Modified Capabilities

- `attempts`: Provision declared services and resolve bindings before staging a deployment; fail safely when provisioning or secret resolution fails.
- `api-contract`: Define authenticated HTTP operations for secret writes and metadata without MCP secret operations.
- `persistence`: Persist service bindings and encrypted secret values with tenant ownership and lifecycle state.

## Impact

- `workbench-core`: app-spec service declarations, provisioning and secret ports, deployment orchestration, and lifecycle records.
- `workbench-adapters`: shared-Postgres provisioning, S3-compatible provisioning, encryption, and fake adapters.
- `workbench-server`: service configuration, secret HTTP routes, and runtime deployment wiring.
- CI: fake adapters cover core behavior; a local Postgres integration path covers the SQL adapter; real S3 tests require explicit opt-in configuration.
- This change builds on `oci-build-and-deploy`, which defines the container deployer, preview environment, and deny-by-default app egress. It does not change the separate pipeline that deploys Workbench itself.
