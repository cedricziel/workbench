# Tasks

Each numbered group is one reviewable PR targeting fewer than 500 changed lines. If a group's measured diff exceeds that target, split it before implementation. Groups 2 and 3 build on the contracts from group 1. Groups 4 and 5 build on groups 1 through 3.

## 1. PR 1 — Sandbox contract and test fake

- [x] 1.1 Add sandbox request, session, command, resource-limit, and result types plus the `Sandbox` port; verify its contract with focused core tests.
- [x] 1.2 Add a fake sandbox adapter that records lifecycle calls and can return bounded output or injected failures; verify tests cover start, transfer, execute, collect, destroy, and cleanup after failure.
- [x] 1.3 Add validation for the sandbox runtime and resource settings without wiring Docker; verify invalid limits and runtime configuration fail with named errors.

## 2. PR 2 — Usage ledger and reservations

- [x] 2.1 Add model usage and reservation domain types with org, project, attempt, provider, model, token counts, and UTC month; verify serialization and budget arithmetic tests.
- [x] 2.2 Add fresh-schema usage and reservation tables plus store operations for atomic queue reservation, usage recording, reconciliation, and release; verify store tests cover concurrency, duplicate recording, and rollback.
- [x] 2.3 Add configured attempt, project-month, and org-month token ceilings and reject queue admission when any reservation cannot fit; verify factory tests prove no attempt is created on rejection.
- [x] 2.4 Document the ledger fields, budget settings, and UTC accounting period in the configuration reference; verify each setting is named exactly as in the parser.

## 3. PR 3 — Metered model gateway

- [x] 3.1 Add the model-gateway port and short-lived attempt credential verifier; verify tests cover valid scope, expiration, revocation, project mismatch, and org mismatch.
- [x] 3.2 Implement a gateway adapter that forwards to one configured OpenAI-compatible upstream, enforces attempt reservations, records provider-reported usage, and sanitizes errors; verify adapter tests use a fake upstream for success, failure, missing usage, and budget exhaustion.
- [x] 3.3 Add the gateway HTTP route and startup validation for provider, model, base URL, credential, and budgets; verify HTTP tests prove credentials and request content are not returned or logged.
- [x] 3.4 Document gateway configuration and explain that no provider or model default exists; verify the documented enabled-mode configuration matches startup validation.

## 4. PR 4 — Docker and gVisor sandbox adapter

- [x] 4.1 Add the Docker adapter using the configured Docker API endpoint and runtime name, fixed opencode image entrypoint, archive transfer, bounded resources, and disposable container lifecycle; verify adapter unit tests with a fake Docker API.
- [ ] 4.2 Enforce gateway and Forge egress through the dedicated sandbox network and host policy contract; verify the opt-in integration test allows those destinations and denies an unlisted host. Completion awaits an opt-in run on a real Linux Docker host with `runsc` and host egress enforcement.
- [x] 4.3 Add the opt-in Docker integration test for `runsc`, resource limits, file transfer, timeout, and cleanup; verify ordinary CI skips it when Docker and gVisor are unavailable.
- [x] 4.4 Document the dedicated Linux host, Docker API endpoint, configured `runsc` name, required egress policy, and explicit loud `runc` dev/test fallback; verify the deployment guide has no hive requirement.

## 5. PR 5 — opencode agent and attempt integration

- [ ] 5.1 Implement the opencode `Agent` adapter over `Sandbox`, with fixed argv, prompt as data, scoped gateway credentials, and output validation; verify fake-sandbox tests cover success, invalid manifest, timeout, nonzero exit, and partial-output rejection. Completion awaits an opt-in run on a real Linux Docker host with `runsc` and host egress enforcement. CLI gateway request behavior is not yet verified.
- [x] 5.2 Wire sandboxed agent selection into startup and the attempt pipeline while preserving template mode for the walking skeleton; verify factory tests prove checkout and push stay factory-owned and that the builder only receives validated output.
- [x] 5.3 Add attempt spans and gateway usage telemetry without prompt, source, request-body, or credential attributes; verify telemetry tests assert allowed fields and reject sensitive values.
- [x] 5.4 Update architecture, runtime configuration, and coding-agent skill documentation; verify links and documented defaults match the implementation.
- [x] 5.5 Run the full Rust checks and the repository verify skill with sandboxed generation disabled, then run the fake sandbox and fake upstream suites; verify Docker integration remains opt-in and does not gate CI.

## Workflow follow-up

- Archive the change after review and implementation are complete.
- Plan worker leasing and remote worker management in the separate `worker-fleet` change.
- Plan generated-app OCI builds separately in `oci-build-and-deploy`.
