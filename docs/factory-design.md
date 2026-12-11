# Factory design (target state)

This document describes what Workbench becomes: a software factory that external
customers use to turn requests into running applications. It is the target the
OpenSpec changes build toward, one slice at a time. For what runs today, see
[architecture.md](architecture.md).

## Summary

A customer in an organization describes an app in a conversation. The factory
keeps the product intent it hears — personas, user stories and jobs to be done —
as records in its own database, then plans and writes the app from those records
with a coding agent in a throwaway sandbox, builds an OCI image, and runs it on
a pluggable runtime with the databases, storage, secrets and domains it
declares. Configurable gates decide where people review or approve along the
way. Every customer prompt and every line of generated code is treated as
untrusted.

Operators and agents work the same factory through one registry: a board of
stages and work items, a conversation console, event agents that answer forge
events, and an MCP surface that exposes the same operations and bundled skills.

## Decisions

| Topic              | Decision                                                                                                          |
| ------------------ | ----------------------------------------------------------------------------------------------------------------- |
| Audience           | External customers. Untrusted input and untrusted generated code.                                                 |
| Ownership          | Organizations with members. Orgs own projects, quotas and usage.                                                  |
| App kinds          | Static sites and SPAs, web apps with a backend, CRUD tools, scheduled jobs.                                       |
| Code generation    | opencode, a coding-agent loop, running in an ephemeral sandbox per attempt.                                       |
| Sandbox            | Docker with the gVisor (`runsc`) runtime, behind a `Sandbox` port.                                                |
| Model access       | Through a factory-owned model gateway. Sandboxes never hold a provider key.                                       |
| Build output       | An OCI image plus an app spec, for every app kind.                                                                |
| Runtime            | Any target behind the `Deployer` port, which translates the app spec.                                             |
| Managed services   | Postgres, object storage, secrets, custom domains with TLS.                                                       |
| Product intent     | Org-level persona library, project-scoped stories and jobs, all maintained by the assistant under bundled skills. |
| Work tracking      | A board of stages and work items per project. An attempt may be linked to a work item.                            |
| Agent surfaces     | Console assistant, MCP clients and event agents share one tool registry and one skill catalog.                    |
| Workflow           | Optional gates: discovery, spec approval, preview, customer promote, operator review.                             |
| Gate configuration | Org policy with project overrides. Orgs can lock gates.                                                           |
| Execution          | A control plane plus a worker fleet, pulling from a durable queue.                                                |

## System overview

```
                 customers, operators
                        │  web console · HTTP API · MCP
                        ▼
┌──────────────────── control plane ─────────────────────┐
│ auth (OIDC) · orgs & policy · projects & discovery     │
│ workflow engine (stages + gates) · attempt queue       │
│ store · event stream · usage ledger · skill library    │
│ model gateway · egress proxy                           │
└───────┬───────────────────────────────┬────────────────┘
        │ worker API (lease, report)    │ Deployer · ServiceProvisioner · Ingress
        ▼                               ▼
┌──────── workers ────────┐     ┌──────── runtime targets ────────┐
│ Sandbox (gVisor)        │     │ Docker host · Kubernetes ·      │
│  ├ agent: opencode      │     │ TrueNAS apps · PaaS             │
│  └ build: image build   │     │ + Postgres · S3 · secrets ·     │
└────────┬────────────────┘     │   ingress/TLS                   │
         │ push                 └─────────────────────────────────┘
         ▼
   git forge (Forgejo) · OCI registry (Forgejo packages)
```

The control plane is the only component that touches the database. Workers are
stateless: they lease work over an authenticated worker API, run sandboxes, and
report results back. That keeps SQLite viable until the control plane itself
needs high availability, and it makes a worker host disposable.

## Attempt workflow

An attempt is one request against a project. Its lifecycle is a fixed sequence
of stages, and each gate either pauses the attempt for a decision or is skipped
by policy.

```
queued
  → specifying          renders the pinned revision into SPEC.md
  → awaiting_spec       customer approves or revises the spec  (if spec gate on)
  → generating          agent edits the repo in a sandbox
  → building            image built in a fresh sandbox
  → previewing          deployed to a per-attempt preview URL (if preview on)
  → awaiting_promote    customer promotes or sends a follow-up
  → awaiting_review     operator approves                   (if review on)
  → deploying           stable URL switched to this version
  → deployed
any stage → failed | rejected | cancelled
```

The current attempt path implements `queued → specifying → generating →
building → deploying → deployed`, with `failed` as its error outcome. The
`specifying` stage commits `SPEC.md` before the code agent runs. It combines the
pinned Product intent block with requirements from the `SpecWriter` port. The
server uses `ModelSpecWriter` when a chat model is configured and
`TemplateSpecWriter` otherwise. Spec approval, preview, promotion, and operator
review remain target workflow stages.

Rules:

- `specifying` always runs and always renders the attempt's discovery revision,
  even when the working set is empty. The spec gate, not the stage, is optional.
- A disabled gate is skipped, and the skip is logged. With every gate off, the
  workflow is `queued → specifying → generating → building → deploying →
deployed`.
- Waiting stages hold no sandbox and no worker. An approval re-enqueues the
  attempt.
- A rejected spec or preview ends the attempt as `rejected`. The customer's
  revision starts a new attempt that carries the conversation forward.
- Only one attempt per project runs at a time. Attempts waiting at a gate do not
  block later attempts from queueing, but promotion uses the newest approved
  version.

### Gate policy

```
effective gate = org lock ?? project setting ?? org default
```

An org sets a default for each gate and may lock it. A project can turn on a
gate the org left off, but cannot turn off a locked gate. Plans (free, paid) are
expressed as org defaults and locks, not as a separate mechanism.

## Product discovery

The factory keeps product intent, not only prompts. Personas, user stories and
jobs to be done live in the control-plane database as records. The assistant
maintains them: a customer describes an app, the assistant records what it
learns as it goes, and revises those records in later conversations. Members may
also correct a record through the API when the assistant got it wrong; the
console does not edit records. Approval, not authorship, is what freezes a
revision.

Personas belong to the org, because the same customer is the same person across
projects. Stories and jobs belong to a project, because they describe one app.

```
org persona library ──attach──▶ project roster ──▶ stories · jobs ──▶ revision ──▶ SPEC.md
        ▲                            ▲                                    │
        └──── assistant, org ────────┴──── assistant, conversation ───────┴── approval
```

Rules:

- A persona belongs to one org and is readable by every project in it. A project
  attaches a subset as its roster; stories and jobs reference a persona on that
  roster. A write that breaks this is rejected by the server, whatever the model
  intended.
- Any member may write the org library, from an org screen or from any project
  conversation.
- Editing a persona creates a new persona version. A project keeps the version it
  attached until it adopts the new one in a discovery revision, so an org-wide
  edit never rewrites a project's approved intent behind its back. Two projects
  editing the same persona produce competing draft versions, which is visible and
  harmless.
- A revision is written at two moments only: when an attempt starts, and when a
  member approves. Revisions are immutable, and editing the working set after one
  is written never changes it.
- Discovery is optional on every app kind. The skill primes the assistant to add
  a persona or sharpen a story as the conversation reveals one, instead of
  waiting to be asked for an interview.
- An attempt records the discovery revision it was built from, including the
  persona versions on the roster. The `specifying` stage renders that revision
  into `SPEC.md`, so generation reads reviewed intent instead of the last chat
  message.
- With the discovery gate off, an attempt renders the newest draft and marks
  itself and `SPEC.md` as built from unapproved discovery. With the gate on, it
  waits at `awaiting_spec` for an approval.
- Archived records stay readable and stay out of new revisions. Archiving a
  persona keeps it in the revisions that already pinned it.
- Projects that predate this start with an empty library. Nothing is inferred
  from their history.

### Agents

Three roles, each with its own system prompt and skill set. A role receives the
context its job needs and fetches the rest with tools, rather than carrying the
whole org in its prompt.

| Role        | Context                                                       | Produces                                       |
| ----------- | ------------------------------------------------------------- | ---------------------------------------------- |
| Assistant   | The conversation, a roster summary, project and attempt tools | Discovery records, project and attempt changes |
| Spec writer | One discovery revision, one request, the app spec             | `SPEC.md`                                      |
| Code agent  | `SPEC.md`, the app spec, the working tree                     | A changed working tree                         |

None of the three is trusted with factory credentials. The assistant and the
spec writer run in the control plane against the model gateway; the code agent
runs inside a sandbox.

### Guardrails

The assistant follows conventions; the server enforces the parts that must not
depend on a model.

| Layer    | Guardrail                                                                                             | Where it lives     |
| -------- | ----------------------------------------------------------------------------------------------------- | ------------------ |
| Prompt   | When to ask versus write, one question at a time, never invent a persona the customer did not confirm | Bundled skill      |
| Prompt   | Shape of a story and a job, the quality bar for acceptance criteria                                   | Bundled skill      |
| Prompt   | How a request becomes a revision and a `SPEC.md`                                                      | Bundled skill      |
| Enforced | Field schema, non-empty text, length caps, valid status                                               | Tool schema, store |
| Enforced | Persona belongs to the org; a story references a persona on the project's roster                      | Store              |
| Enforced | Revisions are immutable; a batch is one transaction; the counter is unique per project                | Store              |
| Enforced | Every write is attributed to the calling member, and a revision records its skill set version         | Store              |
| Enforced | Approval is an HTTP action, never a tool the assistant can call                                       | Registry, MCP      |

Skills are markdown bundled in the factory image and versioned with it. The chat
system prompt carries the skill index; a body loads when the assistant asks for
it. Each discovery revision records the skill set version that shaped it, so a
record traces back to the instructions in force when it was written. A skill is
guidance and can be ignored by a model, so every guardrail worth keeping is also
enforced below it.

### Discovery UX

The assistant writes, the customer reads, and a person decides. The console
reflects that split instead of pretending to be an editor.

| Surface             | Shows                                                                               | Actions                         |
| ------------------- | ----------------------------------------------------------------------------------- | ------------------------------- |
| Org → Personas      | The library with role, current version, and which projects use each persona         | Search, read a version, archive |
| Project → Discovery | Roster with pinned versions, stories grouped by persona, jobs, and a revision strip | Approve, browse revisions       |
| Chat                | One card per `write_discovery` batch, listing every operation with its target       | Read only                       |

Rules:

- The chat card shows the operations and their targets, not just a count. "Add
  Dana (café owner), add story Open a tab" is reviewable; "3 operations" is not.
- Writes apply immediately as unapproved working set. Only approval is gated, and
  approval is an HTTP action in the console. The assistant has no approval tool,
  so it can never approve the revision it just wrote.
- The revision strip states what the next attempt will read: "Revision 7,
  approved by Ada 2 h ago" or "Unapproved changes since revision 6". The
  Discovery tab carries a dot while the working set differs from the newest
  approved revision.
- A roster entry pinned behind the org library says "v4 available". Adopting it
  is a write the assistant performs, not a one-click upgrade across projects,
  because the version changes what every story on that roster renders.
- Empty states name the next step: an empty roster says to describe who the app
  is for, not an empty table with a disabled button.
- The console speaks customer language: "Who it's for" over the roster and "What
  they need" over stories and jobs. "Persona" stays in the API and the URL.

## Open decisions

Agents produce questions that only a person can answer. A run of about 120 PRs
on another project, with an orchestrator and parallel workers, showed that these
questions fall into a few fixed kinds. It also showed that they get lost when
they live only as prose at the end of a report. They get re-asked across workers,
and their answers stay in chat. The factory keeps them as records instead, next
to the discovery records they often change.

| Kind                | What happened                                                        | Typical answer                  |
| ------------------- | -------------------------------------------------------------------- | ------------------------------- |
| `spec-conflict`     | A test shows the code doing X; the spec says Y                       | Spec delta, or a code-fix task  |
| `wording-drift`     | Behavior is right, spec text is off (boundary, dates, language)      | Bulk "approve these rewordings" |
| `direction`         | Several reasonable paths, the choice shapes later work               | Pick one of the offered options |
| `default-applied`   | The agent chose a reversible default and kept going                  | Acknowledge, or override        |
| `customer-question` | Design work needs the end customer, in the customer's language       | Answer on a shared sheet        |
| `data-gap`          | Customer data does not fit the model (column dropped, format absent) | Build it, or accept the gap     |

### Policy for agents

- Decide reversible things with a stated default, file a `default-applied`
  decision, and continue.
- Block only on direction or irreversible choices, and ask them as multiple
  choice: each option with a one-line trade-off, one marked recommended.
- Never resolve a `spec-conflict` by editing the spec or by tagging a test whose
  assertions do not match the scenario. File it and park the scenario.

The policy lives in the skills of the assistant, the spec writer and the code
agent. The parts that must not depend on a model are enforced:

- Agents file decisions and never answer them. Answering is an HTTP action by a
  member, the same rule as discovery approval.
- Agent results carry `decisions[]` and `spec_mismatches[]` against a JSON
  schema. The factory files them, so nobody scrapes prose.
- Filing deduplicates by project and subject: a scenario id, a discovery record,
  or a normalised question. A second agent asking the same thing attaches its
  evidence to the open decision instead of opening another one.

### Decision record

A decision is a work item on the project's board, so it shows up where the work
is and can block the items that depend on it.

| Field           | Meaning                                                                             |
| --------------- | ----------------------------------------------------------------------------------- |
| question, kind  | What is asked and the decision category                                            |
| evidence        | Links to a spec scenario, a test, a code line, a PR, a discovery record, an attempt |
| options         | Each with a trade-off; one marked recommended                                      |
| default_applied | What the agent already did, if anything                                            |
| blocking        | `blocks`, `default-applied`, or `info`                                             |
| audience        | `member` (the org's product owner), `end-customer`, or `operator`                  |
| affects         | Scenarios, stories, work items and attempts that wait on the answer                |
| answer          | Chosen option or text, who answered, when, and what it produced                    |

Gates become decisions too. An attempt at `awaiting_spec` or `awaiting_promote`
opens a `direction` decision with audience `member` and `blocks`, and the gate
verdict is its answer. Workflow gates and open decisions then share one inbox
and one answer path, instead of two approval mechanisms. Write-tool approvals in
chat stay separate. They allow one tool call now, and they are not a record
about the work.

### Inbox and answers

- **Inbox.** One view per org, grouped by blocking level, then kind. Option
  questions are one click. `wording-drift` items can be approved in bulk, and
  `default-applied` items acknowledged in bulk. A digest shows only what changed
  since the member last looked, so nothing is asked twice.
- **Propagation.** An answer produces work instead of only text.
  - A `spec_change` answer on a `spec-conflict`, `spec-mismatch`, or `wording-drift` decision
    creates a spec-change work item.
  - A `code_fix` answer creates a code-fix work item.
  - An answer without an action creates an internal clarification work item;
    members cannot submit the `clarification` action.
  - Explicit `none` records no propagation output for every decision kind.
  - A `direction` answer records no propagation output. Workflow gates own its
    verdict and attempt continuation.
  - Answer responses and history return the typed references stored on the
    append-only answer event.
  - A correction on a linked decision records the latest prior answer event id
    and its produced references in `supersedes`.
  - Every answer lands in a decision log that later agents read through a tool,
    so a settled question stays settled.

A discovery answer uses the same typed operation items as the discovery batch
route:

```json
{
  "answer": "Add this customer profile",
  "action": "discovery_batch",
  "operations": [
    {
      "type": "create_persona",
      "arguments": {
        "name": "Café owner",
        "role": "Runs a neighborhood café",
        "goals": ["Publish today's menu"],
        "pains": [],
        "constraints": []
      }
    }
  ]
}
```
- **Customer sheet.** Decisions with audience `end-customer` export as a
  shareable document in the customer's language: context, the current default,
  and the options. Answers come back into the same records.
- **Reconciliation check.** Spec-coverage tooling flags a scenario that a test
  exercises but cannot claim, because the test asserts different behavior. It
  files that scenario as a `spec-conflict` on its own. In the run above, this
  was the largest source of real questions.
  The current deterministic check supports one signal pair: a
  `workbench:required-file <relative-path>` marker in the committed `SPEC.md`
  and the generated file inventory. It reports a conflict when the required
  file is absent. Semantic specification and implementation signals remain
  unsupported without an assessor.
- **Customer data intake.** "The customer sent a file" is a standard job. The
  factory makes a fixture from the file, runs an import against it, and records
  a column-to-field mapping and the gaps ranked by go-live impact. It files each
  gap as a `data-gap` decision.

## Domain model

| Entity              | Key fields and rules                                                                                                                                                          |
| ------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Org`               | slug, name, plan, gate policy, quotas.                                                                                                                                        |
| `Membership`        | user (OIDC subject) × org × role: `owner`, `admin`, `member`. Operators are a separate global role.                                                                           |
| `Project`           | belongs to one org. Slug, repository, stable URL, gate overrides, declared services.                                                                                          |
| `Persona`           | belongs to one org. Name, role, goals, pains, constraints, origin (`assistant` or `human`), version, archived_at.                                                             |
| `ProjectPersona`    | project × persona × pinned persona version. The project's roster, a subset of the org library.                                                                                |
| `UserStory`         | belongs to one project and one roster persona. Title, `as a / i want / so that`, acceptance criteria, priority, status.                                                       |
| `Job`               | belongs to one project and one roster persona, or none. Situation, motivation, expected outcome, current workaround, status.                                                  |
| `DiscoveryRevision` | belongs to one project. Counter (unique per project), snapshot of its roster and stories and jobs, persona versions, digest, author, skill set version, approved_at.          |
| `Attempt`           | belongs to one project. Prompt, stage, discovery revision, logs, spec, image reference, preview, usage, decision records.                                                     |
| `Decision`          | belongs to one project, as a work item. Kind, question, evidence, options, default applied, blocking, audience, affects, answer. Gate verdicts are answers to gate decisions. |
| `DecisionLog`       | append-only per project: every answer with its decision, actor, time, and the deltas or work items it produced.                                                               |
| `UsageRecord`       | org, project, attempt, kind (`model_tokens`, `sandbox_seconds`, `runtime_seconds`, `storage_bytes`).                                                                          |
| `ServiceBinding`    | project × environment × service kind → provisioned resource + injected env names.                                                                                             |
| `Secret`            | project-scoped name and encrypted value. Readable by the runtime only, never by the agent or the API.                                                                         |
| `Domain`            | project × hostname, verification state, certificate state.                                                                                                                    |

Environments are `preview` (one per attempt, short-lived) and `production` (one
per project, the stable URL).

## Ports

Existing ports keep their roles. New ports are marked with _new_.

| Port                       | Responsibility                                                                        |
| -------------------------- | ------------------------------------------------------------------------------------- |
| `Store`                    | Control-plane persistence.                                                            |
| `Repository`               | Project git repository: provision, checkout, commit, push.                            |
| `Sandbox` _new_            | Start an isolated session, copy files in and out, run commands, enforce limits.       |
| `Agent`                    | Turn a prompt and a working tree into a changed tree. opencode runs inside a Sandbox. |
| `Builder`                  | Turn a working tree into an OCI image and an app spec, inside a Sandbox.              |
| `Registry` _new_           | Store and reference images (Forgejo packages first).                                  |
| `Deployer`                 | Translate the app spec to a runtime target: stage, activate, deactivate, preview.     |
| `ServiceProvisioner` _new_ | Create and delete Postgres databases, buckets, and their credentials.                 |
| `Ingress` _new_            | Route hostnames to deployments and manage TLS (Pangolin or a reverse proxy).          |
| `SecretStore` _new_        | Encrypt and store customer secrets, resolve them at deploy time.                      |
| `ModelGateway` _new_       | Authenticate per-attempt tokens, forward to the upstream model API, meter usage.      |
| `SpecWriter` _new_         | Turn one discovery revision and one request into `SPEC.md`.                           |
| `ChatModel`                | The assistant's conversational model. Separate from code generation.                  |

## App contract

`app.json` grows into an app spec that every kind fills in:

```json
{
  "name": "coffee-shop",
  "kind": "web",
  "build": { "dockerfile": "Dockerfile" },
  "run": { "port": 8080, "health": "/healthz" },
  "services": ["postgres", "object-storage"],
  "env": ["STRIPE_KEY"],
  "schedule": null
}
```

- `kind` is `static`, `web`, or `job`. CRUD tools are `web` apps built on a
  stack the agent's instructions prefer.
- Static sites still produce an image (a small file server), so every deployer
  handles exactly one artifact type.
- `services` lists what the factory provisions and injects as env vars.
- `env` names secrets the customer must set before the app can be promoted.
- `schedule` is a cron expression for `job` apps.

The factory validates the spec. The agent writes it, but the factory never
trusts it beyond the schema.

## Security model

Trust boundaries:

1. **Customer input** reaches the agent only as a prompt and as files in the
   repository.
2. **The agent sandbox** holds the repository and a short-lived gateway token
   scoped to one attempt. It has no factory secrets, no customer secrets, no
   forge credentials, and no route to the control plane except the gateway.
3. **The build sandbox** is a fresh sandbox with no model access. It does not
   reuse the agent's sandbox, so code the agent planted cannot read build
   credentials.
4. **Runtime apps** run under gVisor as well, on a network that cannot reach the
   control plane, workers, or other projects. They receive only their own
   service credentials and secrets.

Rules that follow:

- Network egress from sandboxes goes through the factory's egress proxy, with an
  allowlist of package registries and the model gateway.
- Every sandbox has a wall-clock timeout and CPU, memory, disk and process caps.
  Every attempt has a token budget, which the gateway enforces.
- Generated apps are served from a separate apps domain (for example
  `<slug>.apps.example.com`), never from the factory's origin. A customer's
  JavaScript must never run where the factory's session cookie is valid.
- The factory commits to and pushes the repository itself after the agent exits.
  The agent never receives forge credentials.
- Operators are a global role from the identity provider. Org admins cannot
  grant it.

## Quotas and metering

The gateway and the workers write `UsageRecord`s. Quotas are checked when an
attempt is enqueued and while it runs:

| Quota                     | Enforced at                       |
| ------------------------- | --------------------------------- |
| Concurrent attempts       | enqueue                           |
| Tokens per attempt        | model gateway                     |
| Tokens per month          | enqueue and model gateway         |
| Sandbox minutes per month | enqueue and sandbox timeout       |
| Running apps              | promote                           |
| Storage                   | provisioning and a periodic check |

Billing is out of scope. The ledger is the input a billing provider will need.

## Observability

The control plane, workers and gateway emit OpenTelemetry traces, logs and
metrics. An attempt is one trace, and each stage and sandbox command is a span.
Attempt logs shown to the customer stay a curated, persisted stream, separate
from operator telemetry.

## Roadmap

Each slice is one OpenSpec change, and main stays shippable after each one.

### Shipped

| Area             | What exists today                                                                          |
| ---------------- | ------------------------------------------------------------------------------------------ |
| Projects         | Required names, org-scoped slugs, Forgejo repositories, and stable app URLs.                |
| Attempts         | Durable queue, pipeline stages, curated logs, deployments, one attempt at a time per project. |
| Console          | Overview, Board and Chat destinations, thread history, live updates, installable PWA.      |
| Work board       | Stages, work items, auto-start, success routing, drag and keyboard ordering.                |
| Event agents     | Agents, stored skills, triggers, deliveries, runs, and forge comment replies.               |
| MCP              | One registry, resources, prompts, Server Card, and an authenticated transport.             |
| Auth             | OIDC sessions for people, static bearer tokens for MCP clients.                            |
| Built-in skills  | Six read-only skills share the stored skill catalog and MCP file reads.                     |
| Build identity   | Health, MCP, image labels, and deploy checks report the running commit.                     |
| Attempt pushes   | Attempts use isolated branches and leave the repository's default branch alone.             |
| Telemetry        | Server and browser traces, logs, and metrics export through OpenTelemetry.                  |
| Releases         | Verified tags publish the built image and a Forgejo release with generated notes.            |
| Auth metadata    | Protected-resource metadata returns `404`; OTLP requests require authentication.           |
| Repository URLs  | Public responses hide the internal Forgejo address and preserve stored clone URLs.          |
| Organizations    | Orgs own projects, memberships, roles, quotas, and usage records.                           |
| Discovery        | Org personas and project stories and jobs are revisioned and pinned to attempts.             |
| Decision inbox   | Agent questions and spec mismatches become board decisions with an org inbox and answer log. |
| Workflow gates   | Spec, preview, promote and review gates follow org policy and project overrides and open as inbox decisions. |

### In flight

This change is planned and unapplied.

| Change                       | Outcome                                                          |
| ---------------------------- | ---------------------------------------------------------------- |
| `add-code-change-workspaces` | An attempt can edit a checkout, run checks and publish a branch. |

### Planned

| # | Change                   | Outcome                                                                                                                                                    |
| - | ------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1 | `sandboxed-coding-agent` | opencode generates code in a gVisor sandbox through a metered model gateway. Partly superseded by code change workspaces; the sandbox and metering remain. |
| 2 | `worker-fleet`           | Workers lease attempts over a worker API. Sandboxes run on worker hosts. The control plane owns the queue.                                                 |
| 3 | `oci-build-and-deploy`   | App spec, image builds in a sandbox, a registry, the first container `Deployer`, and the separate apps domain.                                             |
| 5 | `decision-propagation`   | Answers produce spec deltas, code-fix items and discovery writes; the reconciliation check files spec conflicts on its own.                                |
| 6 | `customer-loop`          | Customer question sheets in the customer's language, and customer data intake that files gaps as decisions.                                               |
| 7 | `managed-services`       | Postgres, object storage and secrets, provisioned from the app spec.                                                                                       |
| 8 | `custom-domains`         | Customer domains with verification and TLS through the `Ingress` port.                                                                                    |

`decision-inbox` comes before `workflow-gates` so that gates are built as
decisions from the start, rather than as a second approval mechanism that is
later folded in.

The planned decision workflow and customer loop build on the org ownership and
discovery records already in place. Generated apps still share the factory's
origin until the container deployer ships.

## Open questions

- **Worker hosts.** gVisor needs a Docker daemon with the `runsc` runtime
  installed. Whether hive (TrueNAS) can run that or a separate Linux host is
  needed decides where slice 1 runs its sandboxes.
- **Default model.** The gateway forwards to one configured upstream. Which
  provider and model is the default is still open.
- **Customer identity.** Kanidm serves operators today. External customers may
  need self-service signup, which may mean a different OIDC provider.
- **Preview lifetime.** How long preview deployments live before they are
  collected.
- **Skill authoring.** Whether skills are edited only in the factory image, or
  organizations and projects can add their own. A customer-authored skill is
  instructions inside the factory's own assistant, which is a new trust
  boundary.
- **Draft churn.** Continuous enhancement plus a newest-draft attempt rule means
  drafts accumulate faster than people approve them. How the console shows that
  backlog, and whether it batches approvals per project, is open. The decision
  inbox's digest and bulk answers may cover it.
- **End-customer answers.** An end customer is usually not an org member. Whether
  they answer a sheet through a signed link, a document comment, or a member
  relaying the answer decides whether the factory needs a guest identity.
- **Decision storage.** Whether a decision is a new work item kind on the
  existing board tables or its own table linked from a work item.
