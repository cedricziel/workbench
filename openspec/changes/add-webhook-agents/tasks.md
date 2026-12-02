# Tasks

Two stacked layers. Layer 1 keeps `main` shippable with verified ingress and a
durable audit trail; layer 2 adds definitions, runs, and dispatch. Each layer
ends green on its own.

## 1. Verified webhook ingress (PR 1)

- [x] 1.1 Add the provider-neutral event model to `workbench-core::webhook`
      (`Forge`, `WebhookEventKind`, `WebhookEvent`, `RepoRef`, `Delivery`,
      `DeliveryStatus`, `WebhookReceipt`) and the `WebhookProvider` port with a
      `WebhookRequest` carrying lowercased headers and the raw body; verify a
      round-trip serialization test for every status and kind.
- [x] 1.2 Add an HMAC-SHA256 helper using the `hmac` crate with constant-time
      verification; verify known-answer vectors, a tampered body, a wrong secret, and
      a missing signature all fail, and a valid signature succeeds.
- [x] 1.3 Implement `ForgejoWebhook` and `GithubWebhook` adapters: header
      selection, signature verification, delivery-id fallback hash, and
      normalization for pull requests, issues, issue comments, pull-request
      comments, and pushes; verify recorded fixtures for both providers, including
      an unsupported event and a malformed signed body.
- [x] 1.4 Add webhook configuration (`WORKBENCH_FORGEJO_WEBHOOK_SECRET`,
      `WORKBENCH_GITHUB_WEBHOOK_SECRET`, `WORKBENCH_GITHUB_OWNER`,
      `WORKBENCH_GITHUB_TOKEN`, `WORKBENCH_GITHUB_API_URL`,
      `WORKBENCH_GITHUB_CLONE_URL`) with startup validation and redacted `Debug`;
      verify each partial combination fails naming the missing variable and no
      secret appears in `Debug`.
- [x] 1.5 Add `webhook_deliveries` to the shared Postgres schema, keyed by a
      UUID `id` and a unique `(provider, provider_delivery_id)`, including a
      nullable `run_id`, and implement `EventStore::insert_delivery`,
      `set_delivery_outcome`, `get_delivery`, and `list_deliveries`; verify a
      duplicate insert returns the stored row and a payload is not duplicated.
- [x] 1.6 Add `Factory::receive_webhook`: owner-scope check, durable insert,
      idempotent receipt, and a dispatch seam that records `ignored` with
      `no matching trigger` until layer 2; verify out-of-scope and duplicate
      deliveries never reach the seam twice.
- [x] 1.7 Mount `POST /webhooks/forgejo` and `POST /webhooks/github` with raw
      bodies, a 1 MiB limit, `404` for an unconfigured provider, `401` for a bad
      signature, `400` for a signed unparsable body, `202` on acceptance, and `200`
      on a duplicate; verify every status and that no body is read for an
      unconfigured provider.
- [x] 1.8 Exempt the two webhook routes from `auth::require_auth` in both auth
      modes and prove a session or bearer token does not substitute for a signature;
      verify anonymous signed deliveries succeed while `/api/*` still returns `401`.
- [x] 1.9 Register `list_deliveries` and `get_delivery` in `api::OPERATIONS`
      with Delivery schemas, wire the HTTP handlers and MCP dispatch, and extend the
      contract test; verify the schema keys match the JSON and both surfaces answer.
- [x] 1.10 Update `README.md`, `docs/architecture.md`, and the verify skill with
      the routes, environment variables, signature headers, delivery statuses, and a
      signed `curl`/Python smoke check; run `cargo fmt`, `clippy`, and the workspace
      tests.

## 2. Agents, triggers, and runs (PR 2)

- [x] 2.1 Add `agents`, `skills`, `triggers`, and `agent_runs` to the shared
      Postgres schema; implement `EventStore` CRUD with uniqueness, reference
      checks, newest-first listing, and run state updates; verify each operation
      and that existing project, attempt, session, thread, and board rows are
      untouched.
- [x] 2.2 Add agent, skill, trigger, and run domain types and validation
      (name format, tool allowlist, turn bounds, prompt size, placeholder set,
      provider/event set, action list, repository glob patterns); verify every
      rejection case with a unit test.
- [x] 2.3 Register and implement the agent, skill, and trigger operations over
      HTTP and MCP (`list/create/get/update/delete` for agents and skills,
      `list/create/get/update/delete` for triggers); verify `409` for deleting a
      referenced agent or skill, `400` for invalid definitions, and `404` for
      unknown names.
- [x] 2.4 Replace the layer-1 dispatch seam with trigger matching: first enabled
      match by provider, event, action, and repository pattern; render the
      prompt; fail a delivery on a missing placeholder value or a missing model,
      otherwise create a `queued` run and return its id; verify matching order,
      repository filters, disabled triggers, and every failure reason.
- [x] 2.5 Add the `Workspace` port and a git adapter that clones the configured
      forge repository, fetches the pull ref and base branch, checks out the head,
      and returns the head SHA plus a capped diff; verify against a local bare
      repository that a PR head is checked out, a push commit is checked out, and a
      clone failure is reported without a model call.
- [x] 2.6 Add the `ForgeClient` port and Forgejo and GitHub comment adapters;
      verify against mock HTTP servers that the request path, body, and authorization
      header are correct and that errors never contain the token.
- [x] 2.7 Implement `AgentRunner`: compose the system prompt with skills and the
      event summary, offer only the agent's tools, confine paths, cap every result,
      enforce `max_turns` and `WORKBENCH_RUN_TIMEOUT`, and store the final text as
      output; verify with a scripted `ChatModel`, including traversal attempts,
      truncation, a turn-budget stop, a timeout, and an implicit-output run that
      posts nothing.
- [x] 2.8 Add the per-agent FIFO `RunQueue` and wire it in the composition root,
      moving runs `queued → running → succeeded|failed` with logs; verify two runs on
      one agent run in order, different agents can run concurrently, and startup
      recovery fails an interrupted run.
- [x] 2.9 Register and implement `list_runs` and `get_run` over HTTP and MCP with
      the Run schema; verify newest-first ordering, full logs/output, `404` for an
      unknown id, and no tool that starts a run.
- [x] 2.10 Add an end-to-end test: a signed Forgejo delivery for a pull request
      matches a trigger, checks out a local bare repository at the PR ref, runs a
      scripted model that reads a file and posts a comment, and ends `succeeded`
      with the comment on the mock forge; verify a duplicate delivery makes no
      second run and an out-of-scope repository makes none.
- [x] 2.11 Update `README.md`, `docs/architecture.md`, and the verify skill with
      the agent/skill/trigger examples, run lifecycle, budgets, sandbox limits, and
      a full delivery-to-comment smoke check; run `cargo fmt`, `clippy`, the
      workspace tests, the UI tests, and `scripts/test_deploy_truenas.py`.

## 3. Cross-cutting acceptance

- [x] 3.1 No new route bypasses `Factory`; no surface or pipeline code chooses an
      adapter directly.
- [x] 3.2 Every new operation appears in `/openapi.json` and in `tools/list`,
      and the contract test walks both.
- [x] 3.3 No webhook secret, forge token, signature, or full payload appears in a
      response, log line, or stored run log.
- [x] 3.4 Schema creation is idempotent; existing project, attempt, session,
      thread, and board rows are untouched.
