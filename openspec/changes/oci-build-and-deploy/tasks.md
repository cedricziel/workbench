# Tasks

Each group is one reviewable PR. Keep each implementation PR below 500 changed lines. If the measured diff exceeds that limit, split the group before implementation. Land groups in order unless noted.

## 1. PR 1: App spec contract

- [x] 1.1 Add versioned app spec types and strict TOML parsing for runtime kind, port, health check, env schema, and resource requests and caps; verify parsing and validation with core tests.
- [x] 1.2 Replace `Artifact` metadata with a typed OCI image descriptor at the `Builder` boundary; verify fake builder and factory tests cover digest and app spec propagation.
- [x] 1.3 Add invalid spec cases for unknown fields, unsafe paths, invalid ports, duplicate env names, and values above hard caps; verify the attempt fails before any registry or deployer call.
- [x] 1.4 Remove the `app.json` kind and entry contract so `workbench.app.toml` is the only runtime contract; verify TOML-only projects build and app.json-only projects are rejected.

## 2. PR 2: Registry port and Forgejo adapter

- [x] 2.1 Add the `Registry` port for push-by-digest, lookup, and reference-aware deletion; verify contract tests use a fake registry.
- [x] 2.2 Implement the Forgejo OCI registry adapter with credentials held by the control plane; verify adapter tests cover auth rejection, digest mismatch, retry, and sanitized errors.
- [x] 2.3 Add active, preview, and last-ten image retention records and bounded cleanup; verify cleanup never removes a referenced digest.
- [x] 2.4 Add opt-in registry integration tests and configuration documentation; verify ordinary CI skips them without registry credentials.

## 3. PR 3: Sandboxed OCI builder

- [ ] 3.1 Add the worker-side builder request and result contract, bounded source transfer, and fake worker adapter; verify tests cover archive limits, cancellation, and result validation.
- [ ] 3.2 Implement rootless BuildKit execution in a disposable gVisor sandbox with no mounts, socket, or credentials and with configured egress and resource limits; verify a fake runtime test checks every sandbox option.
- [ ] 3.3 Add opt-in BuildKit integration tests for a small sample app, timeout, denied egress, and cleanup; verify regular CI does not require BuildKit or a container runtime.
- [ ] 3.4 Document build caps and package registry allowlist settings; verify documented names match parsed configuration.

## 4. PR 4: Container runtime and deployment lifecycle

- [x] 4.1 Add deployment candidate, health check, runtime resource, and rollback domain types plus fake `Deployer`; verify factory tests assert stage, activate, deactivate, and rollback order.
- [ ] 4.2 Implement the Docker plus `runsc` runtime adapter to pull by digest and start isolated candidates with no mounts, read-only root, limits, and project networking; verify adapter tests use a fake Docker API.
- [ ] 4.3 Implement health timeout cleanup, active deployment retention, startup reconciliation, and failure rollback; verify tests prove unhealthy candidates cannot replace production.
- [ ] 4.4 Add opt-in runtime tests for gVisor, limits, health checks, cleanup, and network denial; verify CI skips them without the configured runtime host.

## 5. PR 5: Ingress and separate apps domain

- [x] 5.1 Add the `Ingress` port and fake adapter for production and attempt-scoped preview routes; verify idempotence, route removal, and project isolation.
- [x] 5.2 Implement the first reverse-proxy adapter and configurable `WORKBENCH_APPS_BASE_DOMAIN`; verify adapter tests cover route switching and TLS readiness checks.
- [ ] 5.3 Change project and deployment responses to use production hostnames and remove `/apps/...` factory-origin serving routes without aliases; verify HTTP and MCP contracts expose only the new URL shape.
- [ ] 5.4 Update app-hosting and auth specs and tests to prove factory cookies do not reach app hostnames and app containers cannot reach factory networks.

## 6. PR 6: Preview lifecycle and workflow gate

- [ ] 6.1 Add preview URL and expiry to staged deployment metadata and preview gate decision detail; verify existing gate continuation reuses the staged candidate.
- [ ] 6.2 Add 24-hour preview expiry, route removal, container cleanup, and image reference release; verify expiry never changes production routing.
- [ ] 6.3 Update the workflow-gates console and API behavior to show the preview URL and expiry; verify the preview and production URLs point at separate candidates.

## 7. PR 7: Wiring, configuration, and integration coverage

- [ ] 7.1 Wire worker builder, registry, container deployer, and ingress adapters through startup configuration; verify fake adapters exercise the complete pipeline without external services.
- [ ] 7.2 Document required registry, domain, TLS, runtime-host, resource, retention, and preview settings; verify configuration examples contain no hardcoded real domain or secret.
- [ ] 7.3 Add environment-gated integration coverage for Forgejo registry, BuildKit, Docker plus gVisor, and reverse-proxy routing; verify each suite reports a clear skip reason when disabled.
- [ ] 7.4 Run Rust checks, repository scripts, and the verify skill with fakes; verify generated apps are served only from the separate apps domain and the preview gate has a usable URL.

## Follow-up

- If `worker-fleet` lands first, carry the OCI image layout through its build-output archive; otherwise the in-process builder uses the same control-plane registry path.
- Keep custom domains, managed services, and factory self-deployment on separate changes.
- When the container deployer lands, remove `Artifact.dir`, `StaticBuilder`, and `LocalDeployer`.
