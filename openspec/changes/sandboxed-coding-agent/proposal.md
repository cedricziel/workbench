# Proposal

## Why

The attempt pipeline still runs `TemplateAgent`, while code workspaces run checks directly on the factory host. Workbench needs a real coding agent that can process untrusted prompts and repository files without host access or provider credentials, with model usage attributed to the owning org and project.

## What Changes

- Add a `Sandbox` port and a Docker adapter that runs one disposable opencode session with configured `runsc`; permit `runc` only in an explicit dev or test mode and log that choice at startup.
- Add a factory-owned, OpenAI-compatible model gateway. Give each run a short-lived scoped token, enforce configured token budgets, and record provider-reported usage against its org, project, and attempt.
- Restrict sandbox egress to the gateway and configured Forge host. Keep Forge credentials, upstream model credentials, control-plane credentials, and customer secrets outside the sandbox.
- Keep generated prompts, files, and returned code untrusted. Have the factory validate the output, commit and push it, and continue through the existing build and deploy stages.
- Keep CI independent of Docker and gVisor with fake sandbox and fake upstream adapters. Gate Docker behavior behind an opt-in integration test.
- Record worker host and upstream model configuration defaults. Defer a worker fleet and OCI builds.

## Capabilities

### New Capabilities

- `sandboxed-agent`: Disposable, resource-limited coding-agent sessions and their egress and credential boundary.
- `model-gateway`: Attempt-scoped model access, usage metering, durable org and project ledger entries, and configured budgets.

### Modified Capabilities

- `attempts`: Run code generation in the configured sandboxed agent, validate its result, and preserve the existing attempt lifecycle.
- `attempt-queue`: Reserve and enforce configured model budgets for queued and running attempts without breaking per-project serialization.
- `observability`: Trace and report sandbox and gateway work without recording prompts, credentials, or generated source in telemetry.

## Impact

- `workbench-core`: `Sandbox` and model-gateway ports, attempt context, usage and budget domain types, storage contract, fake adapters, and pipeline orchestration.
- `workbench-adapters`: Docker API and `runsc` sandbox adapter, opencode invocation, gateway token and usage handling, and an upstream model adapter.
- `workbench-server`: gateway endpoint, startup validation and wiring, and environment configuration.
- Postgres: fresh-schema usage ledger and budget state; no migration is planned.
- Deployment: a dedicated Linux Docker host with `runsc` is configured through the Docker API. Hive is not assumed to host sandboxes.
- No changes to the existing code-workspace feature, its host-run check behavior, generated-app OCI builds, or worker leasing.
