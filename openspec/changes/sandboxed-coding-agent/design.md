# Design

## Context

See [proposal.md](proposal.md) for the goal. The attempt pipeline owns its checkout, repository commit, builder, and deployer. `Agent::generate` currently writes into a host path through `TemplateAgent`; `Builder::build` receives a `GeneratedProject`. Code workspaces are separate, thread-scoped checkouts with bounded host-run Rust checks. The new sandbox applies to attempt generation only.

The `Org` and `Project` records are durable, but there is no usage ledger or model budget today. `OpenAiChatModel` serves console and event-agent conversations; coding-agent traffic needs a distinct gateway path so those paths keep their current auth and accounting behavior.

## Goals / Non-Goals

**Goals:**

- Isolate opencode and untrusted input from the factory host.
- Keep Forge and provider credentials in factory-controlled services.
- Attribute completed token usage to an org, project, and attempt, and prevent budget oversubscription.
- Keep core and gateway tests independent of Docker, gVisor, and a real provider.
- Keep the existing attempt output, repository, builder, and deployer contracts.

**Non-Goals:**

- Moving workspaces or attempt queue ownership to remote workers.
- Sandboxing the existing code-workspace checks in this slice.
- Building OCI images or changing generated-app deployment.
- Replacing the console or event-agent chat model path.
- Customer-configurable provider credentials, billing, or a worker fleet.

## Decisions

### Keep the sandbox boundary in the core port

Add a `Sandbox` port that opens a run session, transfers an input tree and scoped environment, executes a fixed command, collects a bounded output tree and result, and destroys the session. The coding `Agent` adapter coordinates opencode through this port. Keep `Repository` responsible for checkout, commit, and push. The sandbox never receives repository credentials and cannot push.

A fake `Sandbox` adapter exercises lifecycle, limits, and error paths in core tests. A Docker adapter remains in `workbench-adapters`. This keeps `Factory` as the only pipeline entry point and makes tests independent of host infrastructure.

**Rejected:** Run opencode directly under the factory process. It leaves prompt-injected code with the server user's filesystem and process access. Give the sandbox a Forge token and let it push. That expands the credential boundary and makes failed or partial output harder to control.

### Use a disposable Docker container with the configured gVisor runtime

Run one opencode process in one disposable container per attempt. Build the image with a pinned opencode version. Transfer source through bounded archives rather than bind-mounting the checkout. The adapter passes the model URL, a short-lived attempt token, and only the required runtime variables. It fixes the entrypoint and argv; prompts and repository files are data, never shell syntax.

Configure the Docker API endpoint and runtime name through environment. The default deployment target is a dedicated Linux host with Docker and `runsc`; hive is not assumed to host sandboxes. Require the configured gVisor runtime when sandboxed generation is enabled. Permit `runc` only under an explicit dev or test setting, with a prominent startup log. Do not silently downgrade isolation.

Enforce CPU, memory, disk, process, and wall-clock bounds when creating the container. Use a dedicated sandbox network and host firewall or an egress proxy to allow only the model gateway and configured Forge host. The remote Docker host must provide this egress rule; the Docker API setting alone does not enforce it. Do not mount the Docker socket or host paths into a sandbox.

**Rejected:** Docker defaults with `runc` fallback. A quiet fallback makes the security boundary depend on host setup. Kubernetes or a worker fleet would solve later scale and placement concerns but expands this slice beyond one worker host. Bind-mounting an attempt checkout is simpler but gives a compromised container a direct host filesystem mapping.

### Keep gateway traffic separate from conversational model traffic

Add a model-gateway service path for coding attempts. It accepts only scoped attempt tokens and forwards to one configured OpenAI-compatible upstream. The gateway's provider and model come from configuration; there is no hardcoded default. When sandboxed generation is enabled, startup fails unless provider, model, base URL, and upstream credential are configured.

The server mints a stateless HMAC token scoped to one org, project, and attempt. Its lifetime equals the sandbox wall-clock limit plus a startup margin, and the verifier uses that same configured maximum. The MAC input is domain-separated with `wb-gw-v1.`. The gateway verifies the MAC, loads the claimed attempt and its project, and accepts the token only while the stored attempt is generating. There is no token row or token hash to maintain. Leaving `Generating` is the primary revocation control; the lifetime cap is the backstop. The sandbox sees the gateway URL and token, not the upstream key. Do not reuse the console's `ChatModel` credentials or auth path.

The gateway accepts request bodies up to 1 MiB and reserves `ceil(serialized request bytes / 3)` prompt tokens plus the requested output ceiling. It forwards only the supported chat-completion fields, forces `n` to one, and rejects streaming requests. Successful responses are limited to 1 MiB, checked against `Content-Length` when present, and read in bounded chunks. The opencode CLI is configured with a provider model and a fixed `--model`; its request streaming behavior is not verified until the opt-in Docker run against the pinned image succeeds.

**Rejected:** Let opencode call the provider directly. This leaks provider credentials and bypasses factory budgets. Reuse the existing `ChatModel` endpoint. That path authenticates the factory's conversational model and has no per-attempt usage ledger.

### Reserve budgets atomically and record completed provider usage

Store usage events keyed by org, project, attempt, provider, model, and time, with input and output token counts. Store or derive current-month totals in UTC. Admission reserves each attempt's configured token ceiling against both its project and org monthly budgets in the same transaction that queues the attempt. Gateway calls reserve against the attempt ceiling before forwarding. Reconcile from provider-reported usage after a completed response, release unused tokens, and release the remaining reservation when an attempt ends. Keep usage from failed attempts.

Make budget ceilings explicit operator configuration for the per-attempt, per-project-month, and per-org-month limits. Do not invent numeric limits in this plan. Tests use small deterministic values. Provider usage is authoritative for completed calls; when a successful provider response omits usage, fail the model call rather than accepting a guessed completed usage record.

When a request has been dispatched but fails before a complete provider usage record is available, record the full request reservation as conservative estimated input usage before releasing it. Mark those rows with an `estimated` flag. This keeps monthly totals from losing tokens after timeout, non-success status, malformed or oversized response, missing usage, or a spawned-task failure. A connection failure classified before dispatch releases the reservation without an estimate.

**Rejected:** Update counters after the response only. Concurrent attempts could spend the same remaining budget. Treat prompt-size estimates as provider-reported usage. Tokenization varies by model and an estimate could undercount. Store one running total without event records. That prevents auditing an attempt's usage and rebuilding totals.

### Keep the control plane and generated app stages unchanged

The server remains the queue owner and chooses adapters in startup wiring. The attempt factory checks out the repository, uploads only the worktree and prompt, receives output after container exit, validates the manifest and agent result, and commits through `Repository`. The existing builder and deployer then run as they do now. No user-controlled output runs on the host as part of this design.

**Rejected:** Put repository clone or push inside the container. It requires Forge credentials or a credential proxy and duplicates current `Repository` responsibilities. Move the build into the same sandbox. That would be a separate isolation boundary with different network and cache needs and overlaps the deferred OCI-build change.

### Keep observability content-free

Add child spans for sandbox setup, opencode, gateway calls, and cleanup. Record ids, configured runtime and model, durations, statuses, token counts, and outcomes. Never attach prompts, generated files, raw request or response bodies, or bearer tokens. Keep customer-facing attempt logs curated and separate from operator telemetry.

**Rejected:** Log full opencode output or gateway payloads for debugging. Those can contain customer data, source, and credentials.

## Risks / Trade-offs

- **A compromised container reaches an unlisted host** → Require a restricted network and host-level egress enforcement; test both permitted and denied destinations in the opt-in integration test.
- **A Docker API endpoint grants broad host control** → Keep its credential only in factory configuration, use a dedicated host and least-privilege API proxy where available, and never expose the Docker socket to the sandbox.
- **A provider omits or misstates token usage** → Require usage in successful responses, store provider and model with every event, and test adapter behavior with controlled fake responses.
- **Admission reservations reduce availability while work is queued** → Reserve a fixed configured ceiling and release on cancellation, failure, or completion; review the reservation policy before implementation.
- **Large repositories exceed transfer limits** → Bound archive size and file count; fail the attempt with a clear limit instead of truncating source silently.
- **New runtime configuration makes sandboxed startup fail** → Keep sandboxed agent selection explicit and validate its complete configuration before dispatch starts.
- **Existing workspace checks remain host-run** → Document that this slice hardens attempt generation only; plan workspace sandboxing separately if those checks need to process untrusted code.

## Migration Plan

Use the existing fresh-database upgrade path. Add usage and reservation tables to the schema initializer without a migration. Keep the current template agent available for local walking-skeleton use. Select sandboxed generation explicitly; when selected, validate the Docker endpoint, runtime, egress targets, upstream configuration, and token budgets before starting dispatch. Roll back by disabling the sandboxed agent selection and deploying the prior image with a fresh database. Do not restore a legacy usage layout or dual-read old records.

## Open Questions

These settings remain deployment inputs rather than defaults in code:

- Which provider, model, base URL, and credential should production configure?
- What per-attempt, per-project monthly, and per-org monthly token limits should production use?
- Which dedicated Linux host and Docker API endpoint will run the first sandbox, and what exact `runsc` runtime name does it expose?

The change has safe behavior without answers: no provider or model is selected in code, missing enabled-sandbox configuration fails startup, and the runtime name must be configured. Choose these values before enabling sandboxed generation in production.
