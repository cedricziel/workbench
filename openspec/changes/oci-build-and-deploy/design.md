# Design

## Context

Workbench's current `Builder::build` turns a `GeneratedProject` into a local `Artifact`. `Deployer::stage` materializes an immutable version, `activate` changes the current deployment, and `deactivate` removes the current pointer. `StaticBuilder` copies a tree, while `LocalDeployer` stores trees and a pointer under the data directory. Those implementations establish the two-phase behavior, but they serve apps on the factory origin and do not run app processes.

The factory design already calls for an app spec, a registry, a container deployer, an `Ingress` port, and an apps domain. The in-flight `workflow-gates` change stages a candidate before its preview gate but currently says no preview URL exists. This change supplies a real candidate URL. This plan follows the `worker-fleet` change: workers own sandboxed build execution and hand results back as attempt-scoped archives, while the control plane owns registry coordination, deployment staging, and activation.

## Goals and non-goals

### Goals

- Build an OCI image from a validated, explicit app contract.
- Keep generated build code away from host files, the Docker socket, and factory credentials.
- Push and deploy images by immutable digest.
- Health-check a candidate before exposing it as a preview or activating it.
- Route production and preview apps on a domain separate from the factory origin.
- Test orchestration and adapter boundaries with fakes in ordinary CI.

### Non-goals

- Customer-managed domains or certificates. The `custom-domains` roadmap item remains separate.
- Managed databases, object storage, customer secret entry, scheduled jobs, or billing.
- Kubernetes or a multi-host runtime scheduler.
- Running the factory itself through the generated-app deployer.
- Keeping the static path host as a fallback or alias.

## Decisions

### Use a versioned TOML app spec

Require `workbench.app.toml` at the repository root. Version 1 declares `kind` (`web` or `static`), a container port, a health check, environment variable names and types, and resource requests and maxima. Validate it in core before invoking the builder. Reject unknown keys, absolute or parent-traversing paths, invalid ports, duplicate env names, and requests above operator maxima. Do not execute arbitrary hooks from the spec on the factory host.

Use TOML because generated repositories already use TOML configuration and it can be reviewed without a generator-specific schema service. `static` apps still become images with a small file server, so the deployer handles one artifact kind. Defer `job` apps until scheduling has its own lifecycle contract.

Accept container ports from 1024 through 65535. App containers run as rootless processes with capabilities dropped, so they cannot bind privileged ports.

**Rejected:** Infer the run command and port from repository files. Inference is ambiguous and can silently expose the wrong process. Keep a second runtime contract alongside the app spec. That would make build and runtime metadata disagree.

### Build in a fresh rootless BuildKit sandbox

Keep the `Builder` port as the factory's build boundary, but replace its local path artifact with an OCI image descriptor that includes repository, digest, and validated app spec. A worker-side builder starts a disposable rootless BuildKit session using a pinned builder image. It transfers a bounded source archive; it does not bind-mount the checkout, expose a Docker socket, or run build instructions on the host. A registry adapter owned by the control plane pushes the resulting OCI layout and resolves its digest. The sandbox receives neither Forgejo credentials nor runtime secrets.

Apply no-new-privileges, a read-only root filesystem except bounded scratch, dropped capabilities, seccomp, CPU, memory, process, disk, and wall-clock limits. Restrict egress to configured package registries through the build proxy. Build images have no network access at runtime by default; runtime app egress is deny-by-default with explicit service access added by the later managed-services change.

**Rejected:** Mount the host Docker socket into a normal builder container. Build instructions can take over the worker host. Use a privileged Docker-in-Docker daemon. That creates a large host escape boundary. Run BuildKit on the factory server. The worker contract is the intended execution boundary and avoids coupling server availability to builds.

### Use Forgejo's OCI registry by default and address images by digest

Add a `Registry` port. Configure its endpoint, namespace, and credential through environment. Default to the Forgejo registry endpoint and repository namespace derived from the project. Push only after the build succeeds, and pass credentials to the registry client outside the build sandbox. Keep tags for human navigation if useful, but deploy only a digest reference.

Keep the active production digest, the last ten successfully activated digests per project, and any unexpired preview digest. Delete older images during a bounded garbage-collection pass. Failed or incomplete pushes are eligible for cleanup after 24 hours. Do not delete a digest while a deployment or preview references it.

**Rejected:** Deploy a mutable `latest` tag. A retry or race could change its content between build and pull. Store image archives on the factory disk. That prevents remote workers from handing artifacts to the control plane without a file-sharing contract.

### Stage by pull, start, and health check; activate through ingress

The container `Deployer` pulls the digest on the configured runtime host, starts a candidate with the validated resource limits, and waits for the configured HTTP or TCP health check. Health checks run in a short-lived probe container on the candidate's internal project network. The probe image is operator-configured and pinned by sha256 digest. HTTP probes make one GET with redirects and proxy use disabled; TCP probes make one connection. The probe container uses `runsc`, a read-only root, no capabilities, no-new-privileges, a non-root uid, and bounded CPU, memory, processes, and storage. It is removed after the result is read. No app or probe port is published on the host. A successful `stage` returns immutable deployment metadata and a preview URL. The candidate is not the production target yet. `activate` changes the `Ingress` route to the candidate. Keep the prior healthy deployment running until activation succeeds and the rollback window ends. `deactivate` removes production routing; rollback switches the route to the last healthy deployment.

Run the first adapter on the worker's Docker host. Allow `WORKBENCH_RUNTIME_DOCKER_HOST` to select a separate Linux host when the operator separates build and runtime. Fail startup if no runtime endpoint or gVisor runtime is available. The first adapter requires Docker with `runsc`; do not silently fall back to `runc`.

Use a project network per app and factory instance, with `Internal=true`; no host mounts, no privileged mode, no image-declared `VOLUME`s, no published host ports, a read-only root filesystem, a writable size-limited temp directory, no-new-privileges, dropped capabilities, and per-container CPU, memory, pids, and storage caps. The runtime rejects images that declare `VOLUME` paths. Docker's `StorageOpt.size` requires a storage driver that supports per-container size limits; startup or container creation fails clearly if the driver cannot honor the requested cap. Block access to control-plane and worker subnets at the host firewall. Use `runsc` for app containers as well as build sandboxes.

**Rejected:** Point production traffic directly at a candidate during `stage`. The preview gate must inspect the candidate without changing production. Stop the prior container before the new health check. That makes a bad release an outage and removes the rollback target.

### Add an `Ingress` port for production and attempt preview hosts

Add an `Ingress` port that creates, changes, and removes hostname-to-deployment routes. The first adapter writes routes for the existing reverse proxy through its supported API or config interface. Avoid embedding that proxy's details in `Factory` or `Deployer`.

Require `WORKBENCH_APPS_BASE_DOMAIN`, for example `apps.example.net`; derive production hosts as `<project-slug>--<org-slug>.<base-domain>` and previews as `<attempt12>--<project-slug>--<org-slug>.<base-domain>`, where `attempt12` is the first 12 hexadecimal characters of the attempt UUID. Every app hostname is one label below the configured base domain, so one `*.<base-domain>` wildcard certificate covers both production and preview hosts. Slugs must be lowercase DNS labels and must not contain `--`. Each hostname label must fit the DNS 63-character limit. When the complete project and org portion would exceed that limit, truncate both slug portions deterministically and append `--` plus the first six hexadecimal characters of SHA-256 over the full `<project-slug>--<org-slug>` input. Production allows a 63-character project/org label; previews reserve 14 characters for the attempt prefix and separator, so their project/org label is limited to 49 characters. The same inputs always produce the same label. The domain is configuration, never a compiled default. Require DNS wildcard records and a wildcard certificate to be provisioned by the operator. This slice does not issue certificates. App responses do not receive factory cookies, and runtime networks cannot reach the factory origin.

For the Caddy adapter, configure the target server's routes array and insert new routes at index zero so an existing terminal catch-all cannot shadow app hostnames. Update an existing route with `PATCH /id/{id}`; create a missing route with `PUT {routes_path}/0`.

Configure the apps base domain as a dedicated registrable domain, ideally listed in the Public Suffix List's private section. Production and preview hosts share that parent domain, which permits sibling apps to set cookies that affect one another unless browsers treat the apps domain as a public suffix. Task 5.4 must carry this cookie-isolation decision into app-hosting and auth behavior.

The first adapter targets Caddy's admin API. Configure the routes array with `WORKBENCH_CADDY_ROUTES_PATH` (default `/config/apps/http/servers/srv0/routes`), and configure the proxy listener checked by TLS readiness with `WORKBENCH_APPS_PROXY_ADDRESS` as a socket address. The adapter verifies the routes array on its first operation and performs a hostname-specific TLS handshake through that listener before reporting readiness.

**Rejected:** Continue serving `/apps/...` through the factory. That puts customer JavaScript on the factory origin. Add arbitrary customer domains now. Verification and certificate ownership need a separate lifecycle and remain in `custom-domains`.

### Give preview gates a URL and bounded lifetime

After a candidate passes health checks, register its preview host and include the URL and expiry timestamp in deployment metadata and the gate decision. The preview gate waits at the existing staged-candidate checkpoint. Proceed activates the same candidate; stop removes its preview route and container. A preview has a default lifetime of 24 hours, extended only by a new explicit operator configuration. Expiration removes the candidate and route but leaves production untouched.

**Rejected:** Use a production host with a temporary route for preview. That changes the live app during review. Keep an unbounded preview alive until another attempt. Abandoned branches would consume runtime and registry capacity indefinitely.

### Keep the worker build and control-plane deployment responsibilities separate

Workers receive a build request and upload the resulting OCI image layout as a `worker-fleet` build-output archive, with a sanitized build result. The control plane validates the archive, pushes it through the `Registry` port, and records the resolved digest. They do not receive runtime credentials, mutate routes, or activate deployments. The control plane owns the `Registry`, `Deployer`, and `Ingress` ports and drives stage, gate, activation, and rollback. In the first deployment, worker and runtime endpoints may refer to the same host, but credentials and APIs stay separate.

This matches the `worker-fleet` archive handoff and stays implementable with the current in-process pipeline before that change lands: the in-process builder hands the OCI layout to the same control-plane registry path.

Container runtime work (group 4) lands ahead of the sandboxed OCI builder (group 3), because group 3 depends on worker-fleet archive transfer. The runtime adapter consumes the existing OCI image descriptor and remains independent of how that image was built.

### Make fake adapters the CI contract

Use fake builder, registry, runtime, and ingress adapters in core and server tests. Assert call order, digest propagation, health failure cleanup, rollback, preview expiry, and route isolation. Gate real BuildKit, Forgejo registry, Docker plus `runsc`, and reverse-proxy tests behind explicit integration-test configuration. Ordinary CI must not need a daemon or network credentials.

## Resolved defaults

These are initial operator defaults for this slice. Operators may tighten them. They may not configure values above the hard caps in the app spec validator.

| Area | Default |
| --- | --- |
| App contract | Root `workbench.app.toml`, version 1; `web` and `static` kinds |
| Registry | Forgejo OCI registry, configured endpoint and namespace; deploy by digest |
| Apps domain | Required `WORKBENCH_APPS_BASE_DOMAIN`; no hardcoded public domain |
| Host format | One app label under the base domain; `--` separates validated slugs |
| TLS | Operator-provisioned `*.<base-domain>` certificate and wildcard DNS |
| Build method | Rootless BuildKit in a disposable sandbox; no socket or host mounts |
| Build budget | 2 CPU, 4 GiB memory, 10 GiB scratch, 256 processes, 20 minute timeout |
| Per-app default cap | 1 CPU, 512 MiB memory, 128 processes, 1 GiB writable temp storage |
| Per-app hard cap | 4 CPU, 4 GiB memory, 512 processes, 4 GiB writable temp storage |
| Runtime host | Worker Docker host by default; `WORKBENCH_RUNTIME_DOCKER_HOST` selects a separate host |
| Runtime | Docker with `runsc`; missing gVisor is a startup error |
| Preview lifetime | 24 hours after successful staging |
| Image retention | Active image, last 10 activated images per project, and all unexpired previews |
| Failed push retention | Unreferenced blobs eligible for cleanup after 24 hours |
| App egress | Deny by default; package registries only during build through a proxy |

## Open questions

- Active deployment records currently live in process memory; decide whether the adapter should persist or reconstruct them from a durable route/deployment record.
- Rejected-gate candidates remain running until preview expiry; decide whether the gate stop path should stop them immediately while preserving the preview cleanup record.
- Project Docker networks are not garbage-collected when their last deployment is removed; add bounded network cleanup.
- Should startup derive the default registry URL and image namespace from `WORKBENCH_FORGEJO_HOST` and `WORKBENCH_FORGEJO_OWNER`, or require explicit registry settings? The adapter currently accepts an explicit endpoint and control-plane credential; startup wiring remains in task group 7.

## User questions

- Which reverse proxy should the first `Ingress` adapter target, and which route-management API or configuration interface should it use?
- Should production host labels follow `<project>.<org>` as specified, or use an org-first shape such as `<org>.<project>`?
- Should the initial app contract include only `web` and `static`, or is a first release required to run scheduled jobs?
- Should the preview lifetime be longer or shorter than the 24-hour default for a typical review cycle?
- Which extra package registries, if any, should the build egress proxy allow by default?

These questions do not block planning. Defaults above allow implementation and fake-based CI to proceed; operators must supply the required domain, registry credentials, and runtime endpoint before enabling the adapters.

## Risks

- **A malicious build escapes the sandbox.** Rootless BuildKit reduces privilege but does not remove kernel risk. Use gVisor, strict resource caps, no mounts, and a dedicated worker host. Keep a real integration test opt-in.
- **A compromised app reaches factory services.** Apply host firewall rules and per-project networks. Test denied control-plane and worker addresses on the runtime host.
- **Ingress and runtime state diverge after a crash.** Make route changes idempotent and reconcile current deployment records at startup before serving traffic.
- **A registry deletes an in-use digest.** Protect active and preview references in the retention index. Test cleanup with deliberately shared digests.
- **DNS or wildcard TLS is misconfigured.** Check adapter readiness before accepting builds and return a clear operator error. Document that DNS and certificates are provisioned outside this slice.
- **The in-flight workflow-gates plan conflicts with the preview URL contract.** This change updates its preview requirement; implementation must land with compatible gate decision fields before exposing the UI.
