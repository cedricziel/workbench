# Design

## Context

`Stage` currently moves from `queued` through `specifying`, `generating`, `building`, and `deploying` to `deployed` or `failed`. There are no waiting states. The dispatcher claims queued rows and the store's partial indexes enforce one running attempt per project. `Deployer::stage` creates a candidate before `Deployer::activate` changes the live pointer. The decision inbox already stores `direction` decisions, answer events, and actor attribution.

The current store applies one schema batch under an advisory lock, uses `ADD COLUMN IF NOT EXISTS` for existing tables, and records the current `SCHEMA_VERSION` in `workbench_schema`. This change follows that pattern.

See proposal.md for the motivation and the spec deltas for observable behavior.

## Goals / Non-Goals

**Goals:**

- Let org policy and project configuration decide which gates pause an attempt.
- Preserve a durable checkpoint while an attempt waits, then continue or stop it through the existing decision answer path.
- Keep waiting attempts out of worker claims while still reserving their project.
- Keep policy, decision, attempt, HTTP, MCP, and console behavior aligned through `Factory` and the shared operation registry.

**Non-Goals:**

- Adding a sandbox, container deployer, worker fleet, separate preview host, or isolated preview runtime.
- Supporting customer-audience answers or adding another approval table or answer endpoint.
- Resuming arbitrary attempts interrupted during generation, build, or deploy. Existing recovery continues to fail those attempts.

## Decisions

### 1. Store gate configuration as policy and nullable project overrides

Store one policy value per gate on the org and one nullable override per gate on the project. A new org starts with all gates disabled and unlocked. A missing project override inherits the org value. A locked org value wins over any override. This makes the effective value deterministic and lets the console show both the source and result.

Use the existing project and org identities as keys. Do not create a separate gate-configuration service or cache effective values in memory. Compute effective values in `Factory` from the persisted policy and overrides.

**Alternative rejected:** Store only an effective boolean on each project. That loses the distinction between an inherited setting and an explicit project choice, and it cannot represent an org lock.

### 2. Pause at four named checkpoints in a fixed order

Use this order: `spec`, `preview`, `operator-review`, then `promote`.

- `spec` pauses after the spec writer commits `SPEC.md` and before generation.
- `preview` pauses after the current deployer stages a candidate and before activation.
- `operator-review` pauses at the same staged-candidate checkpoint, after preview review when enabled.
- `promote` pauses after the other enabled staged-candidate gates and before activation.

The post-stage gates are sequential. A disabled gate is skipped. A `proceed` verdict advances to the next enabled gate or activation. The stage ordering makes attempts predictable when several gates are on and ensures that each answer refers to one decision.

**Alternative rejected:** Treat gates as independent flags checked in unrelated request handlers. That makes ordering and repeated answers unclear and can let one path activate a candidate before another gate runs.

### 3. Persist a resume checkpoint and reuse the attempt deployment

Add the four `awaiting_*` values to the attempt stage contract. Persist the current gate decision link and a resume checkpoint with the attempt. For a spec pause, the checkpoint resumes at generation. For post-stage pauses, persist the `Deployment` returned by `stage` in the checkpoint and resume at the next gate or activation. Keep `attempt.deployment` empty until the candidate passes its gates and the attempt reaches the existing deployed transition. An allowing answer moves the attempt to `queued`; the existing dispatcher claims it and continues from that checkpoint.

Do not hold a worker while a person reviews a decision. Waiting attempts are not claimable, but they continue to reserve their project so a later attempt cannot overtake them. Recovery preserves gate waits and checkpoints after restart. Recovery still fails attempts that were actively executing when the process stopped.

**Alternative rejected:** Keep the attempt's worker task asleep until someone answers. That consumes a concurrency slot for an unbounded time and loses the wait on restart.

**Alternative rejected:** Re-run the entire pipeline after an answer. That repeats model and build work, can duplicate agent decisions, and may stage a different candidate from the one reviewed.

### 4. Link gate decisions to attempts and reuse decision answers

Create each gate as a `direction` work-item decision with options `proceed` and `stop`. Use `blocks-work` and `member` audience for `spec`. Use `blocks-release` and `member` audience for `preview` and `promote`. Use `blocks-release` and `operator` audience for `operator-review`. Store a gate-to-attempt link so the answer transaction can find the waiting attempt and advance it atomically.

For `member` audience, any member of the owning org may answer, matching current decision policy. For `operator` audience, require org `admin` or `owner`, the closest existing operator authority in the membership model. Restrict gate answers to `proceed` and `stop`. Write the answer to the decision's existing current-answer fields and append-only answer event. The answer transaction changes the attempt to `queued` or `failed` in the same commit.

**Alternative rejected:** Add gate-specific approvals, verdict rows, or routes. That duplicates the existing inbox lifecycle and creates two answer histories for one pause.

**Alternative rejected:** Let every org member answer operator review. The membership model already distinguishes admin and owner, and operator review needs a stricter role than ordinary product direction.

### 5. Define preview against the current deployer boundary

The preview gate runs after `Deployer::stage` and before `Deployer::activate`. The decision can identify the attempt and staged deployment metadata. It must not advertise a preview URL because the current `LocalDeployer` stages an immutable version tree but serves it only after the current pointer switches. Reviewers approve continuation from the staged candidate without opening a separate runtime.

**Alternative rejected:** Add a temporary public URL or serve the staged tree through the factory. Neither path exists today, and either would introduce routing and isolation decisions outside this change.

### 6. Keep writes HTTP-only and reads in the shared registry

Add org policy and project override reads and writes to `Factory`. Expose the reads through the shared registry as HTTP operations and the MCP `get_workflow_gates` read tool. Keep policy mutations and decision answers HTTP-only. This follows the existing rule that an agent can inspect decisions but cannot answer them. The console uses the same HTTP operations and existing answer control.

Use `GET/PATCH /api/orgs/:org_id/workflow-policy` and `GET/PATCH /api/projects/:id/workflow-gates`. Reuse `POST /api/orgs/:org_id/decisions/:decision_id/answer` for verdicts. Do not add a gate answer endpoint.

**Alternative rejected:** Add MCP mutation or answer tools. That would let an agent change the policy that governs its own attempt or approve its own gate.

### 7. Extend the existing schema batch without a compatibility path

Add policy, override, checkpoint, and gate-link storage to the existing schema batch. Use `ADD COLUMN IF NOT EXISTS` for changed tables, bump `SCHEMA_VERSION`, and preserve the single marker-row pattern. Do not add aliases, dual reads, or a data migration. The supported upgrade path remains the repository's fresh/current schema batch.

**Alternative rejected:** Add a parallel migration chain or support both the old and new attempt-stage contracts. The repository explicitly does not support backward compatibility.

## Risks / Trade-offs

- **A waiting gate reserves a project indefinitely** → show the waiting attempt in the board and inbox; let an authorized reviewer proceed or stop it.
- **The preview gate cannot show a running app** → identify staged metadata only and state that no preview URL exists.
- **Several enabled gates create several decisions for one candidate** → use the fixed order and create only the next gate decision; retain earlier answers in decision history.
- **A failed attempt update could strand a gate answer** → answer the decision and update its attempt in one store transaction, then wake workers after commit.
- **Org locks can surprise project members** → return the org value, lock, project override, and effective value together in API and console reads.
- **Operator audience has no dedicated operator identity** → use org admins and owners as operators until the product adds a separate operator identity.
- **Schema changes touch attempt indexes and recovery** → update all active/running predicates and add store tests for claim exclusion, project reservation, persistence, transaction rollback, and recovery.

## Migration Plan

Add the new columns and tables in one schema batch using the established `ADD COLUMN IF NOT EXISTS` pattern. Bump `SCHEMA_VERSION` and write its marker row with the batch. Update API and stage serialization as one breaking contract. No legacy stage aliases, dual reads, or data migration are supported. Verify a fresh schema and the existing schema-marker rerun path before deploying.

## Resolved Defaults

- All four gates start disabled and unlocked for every new org.
- Project overrides start unset and inherit org policy.
- A lock pins the org's enabled value and rejects project override changes.
- Org owners and admins edit org policy. Any org member edits an unlocked project override.
- Any org member answers member-audience gates. Only org owners and admins answer operator review.
- Gate order is `spec`, `preview`, `operator-review`, `promote`.
- `proceed` continues and `stop` ends the attempt as `failed` with a gate-stop reason.
- Preview means the staged candidate before activation. It has no separate URL or runtime.
- Gate waits survive process restart and keep their project reserved. Executing attempts continue to follow existing restart failure behavior.
- Gate policy writes and answers remain HTTP-only. MCP exposes only an effective gate read.

## Open Questions

None. The defaults above resolve role mapping, gate order, verdict values, preview limits, and restart behavior for this implementation slice.
