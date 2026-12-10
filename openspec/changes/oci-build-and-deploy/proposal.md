# Proposal

## Why

Workbench currently builds generated projects as static files and serves them under a path on the factory host. It cannot run web applications, offer a real staged preview, or isolate customer code from the factory origin.

## What Changes

- Define a versioned app spec in each generated repository with runtime kind, listen port, health check, environment schema, and resource requests and limits.
- Build OCI images in a disposable sandbox with no Docker socket or host mounts, then push immutable references to a configured registry.
- Add a container `Deployer` that starts and health-checks an isolated candidate during `stage`, switches traffic during `activate`, and supports deactivation and rollback.
- Add an `Ingress` port and first routing adapter for a configurable apps base domain, with per-project stable production hosts and per-attempt preview hosts.
- Give the workflow preview gate the staged candidate's preview URL and a bounded lifetime.
- Keep image-build, registry, runtime, and ingress tests fake-based in CI. Keep tests against real infrastructure opt-in.

## Capabilities

### New Capabilities

- `app-builds`: App spec validation, sandboxed OCI image builds, and immutable registry references.
- `container-deployments`: Candidate staging, health checks, activation, rollback, and resource limits.
- `app-ingress`: Project and preview host routing on a separate apps domain.

### Modified Capabilities

- `attempts`: Carry the validated app spec and image through build and staged deployment, and retain candidate preview metadata.
- `app-hosting`: Replace factory-origin path hosting with project hostnames on a separate apps domain.

## Impact

- `workbench-core`: app spec, image reference, registry and ingress ports, deployment metadata, and factory orchestration.
- `workbench-adapters`: sandboxed builder, Forgejo registry adapter, container runtime deployer, and ingress adapter.
- `workbench-server`: configuration and wiring for registry, runtime host, apps base domain, and ingress.
- Generated repositories: required app spec and runtime contract. Existing app paths and deployment URL fields change without compatibility aliases.
- CI: fakes cover all adapter boundaries. Real BuildKit, registry, runtime, and routing checks run only when explicitly enabled.
