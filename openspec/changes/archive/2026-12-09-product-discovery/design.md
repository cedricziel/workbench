# Design

## Context

Today an attempt is `queued → generating → building → deploying → deployed`, and
the agent receives the prompt plus the repository. There is no place to record
product intent, and no stage between the request and the code.

This change depends on the `orgs-and-tenancy` slice. That slice owns `Org`,
`Membership`, the caller's identity, and the checks that stop a caller from
touching another org. Nothing here re-implements them.

## Prerequisites

`orgs-and-tenancy` SHALL land first, and it SHALL provide:

- `Org` and `Membership` records with `owner`, `admin` and `member` roles.
- An authenticated `Actor` on every HTTP request and MCP call, resolved from the
  session or a configured operator identity.
- A way for the MCP toolset to know the actor: today `Toolset` holds only a
  `Factory`, and the stdio transport has no caller at all.

If that plumbing is absent, this change does not start. The tasks below consume
it and do not fake it.

## Goals / Non-Goals

**Goals:**

- Intent that survives a conversation, is reviewable, and is pinned to what an
  attempt actually read.
- One registry, one domain service, so the granular HTTP surface and the batched
  tool cannot drift.
- A `SPEC.md` whose product-intent section is reproducible and testable.
- Guardrails that hold when the model ignores its instructions.

**Non-Goals:**

- The discovery gate and `awaiting_spec` blocking, which belong to
  `workflow-gates`.
- Backfill for projects created before this change.
- Customer-authored skills.
- New prompts for the code agent. It reads `SPEC.md` from its working tree and
  needs no new instruction.

## Decisions

### 1. Personas are versioned; approval lives on the project revision

A persona is a row plus immutable version rows. Editing produces a new version
and never mutates an old one, so a rendered revision cannot change under a
reader. There is no per-persona approval state: a persona version is approved
when a project revision that pins it is approved, in that project's context.

Each version, story and job records the member who created it and the member who
last edited it, taken from the authenticated actor. "The assistant wrote it" is
not an actor; the member the assistant acts for is.

### 2. A mutable working set plus snapshots at two moments

Personas, roster, stories and jobs are edited in place. An immutable
`DiscoveryRevision` is written when an attempt is created and when a member
approves. "Newest draft" is the current working set.

A revision is identified by project and counter, unique per project, and carries
a digest of its canonical snapshot. The digest drives idempotent approval and
lets two identical revisions be recognised. An attempt stores the counter.

Writing the snapshot at attempt creation rather than inside `specifying` keeps
one moment per attempt and lets the submit response carry the revision. A
revision created this way has `approved_at` null.

### 3. Org-scoped, applied after `orgs-and-tenancy`

Personas belong to an org because the same customer is the same person across
projects. Stories and jobs belong to a project because they describe one app.

### 4. The registry grows a tool mapping

The current registry is one operation to one tool, and the contract test asserts
`tools.len() == operations.len()`. That cannot express a batched tool.

Each registry entry gains an optional HTTP method and path and an optional MCP
tool name, with at least one present. Several operations may name the same tool.
`write_discovery` is one tool over the entity operations; entity CRUD is
HTTP-only; `wait_for_attempt` stays MCP-only. Parity becomes "every operation is
reachable on a declared surface", and the contract test asserts the tool list is
exactly the distinct tool names.

Alternative: keep the 1:1 model and expose 24 tools. Rejected: the prompt pays
for every schema, and the chat becomes a stream of small approval cards.

Alternative: keep the batch MCP-only. Rejected: it is a silent second exception
to parity and the two paths drift.

### 5. Deterministic product-intent block

`SPEC.md` has a fixed `## Product intent` section rendered from the revision:
personas, then jobs, then stories grouped by persona, numbered criteria. The spec
writer writes the rest of the document.

The factory drops model-authored revision and approval lines so they cannot
impersonate the approval record.

Ordering is total: personas by name, jobs by persona name then situation,
stories by priority (`must`, `should`, `could`) then title. Two renders of the
same revision are byte-identical.

### 6. Optimistic concurrency on persona writes

Every persona has a version. An update names the `base_version` it started from.
A mismatch returns `409` with the current record. Two projects editing one
persona can both succeed, in sequence, with one version each; neither silently
erases the other.

### 7. Configurable limits, defaults in code

`WORKBENCH_MAX_PERSONAS_PER_ORG` (default 50),
`WORKBENCH_MAX_STORIES_PER_PROJECT` (default 100) and
`WORKBENCH_MAX_JOBS_PER_PROJECT` (default 40). Exceeding a limit returns `409`
naming the limit and its configured value.

### 8. `specifying` renders; it does not snapshot

The stage reads the attempt's pinned revision, renders the block, asks the spec
writer for the remainder, writes `SPEC.md`, and commits it through the
`Repository` port before `generating`. It runs for every attempt, including one
with an empty working set, which renders the block's empty line. The optional
spec gate is what pauses; the stage itself is unconditional.

### 9. Approval is an HTTP action, not a tool

`approve_discovery` is deliberately absent from the MCP inventory. Write tools
already pause at the chat approval gate, so a tool would work; but a tool that
exists to grant the revision its own contents were written under is a second
decision on top of the first. A person approves in the console, and external MCP
agents cannot approve at all. This is a declared one-sided operation in the
registry, not an accident.

### 10. No backfill

Projects that exist before this change start with an empty working set. The
first attempt renders an empty block. Nothing is inferred from attempt history.

## Delivery

One change, three pull requests, following the same shape as
`2026-12-02-conversational-factory`:

1. Storage, domain, HTTP surface, registry changes.
2. MCP tools and the assistant prompt.
3. `specifying` stage, renderer, spec writer, attempt schema.

PR 1 cannot merge before the orgs slice. PR 3 changes the attempt payload that
PR 1 already stores, which is intended: the attempt gains its revision once the
attempt-creation path moves.

## Risks / Trade-offs

- **Identity is a prerequisite, not a detail.** Without an actor threaded into
  the toolset, org isolation is decorative. The first task checks for it before
  any table is written.
- **Batch approval is not a thing.** Writes apply immediately as unapproved
  working set; only approval is gated. A prompt-injected write can pollute the
  working set, but it cannot change what an approved revision means.
- **Cards, not diffs, in chat.** The card lists operations and targets; it does
  not render a field-level diff. The console's revision view is where a diff
  belongs.
- **Spec writer drift.** The block is rendered, not generated, and the spec
  writer is told not to contradict it.
- **Cross-project forks.** Two projects can evolve one persona into competing
  versions. Versions are visible and pinned; adopting one is explicit.

## Migration Plan

1. Ship the schema and HTTP surface after the orgs slice.
2. Ship the tools and the assistant prompt.
3. Ship `specifying` and the attempt schema change.

The tables are new, existing projects are not backfilled, and rollback is the
previous image.

## Open Questions

- Whether `workflow-gates` blocks on the newest approved revision or on any
  approved revision at or after the attempt's creation. The revision table
  supports either.
- How the console surfaces a revision written under an older build, beyond the
  recorded version string.
