# Design

## Context

`Factory::answer_decision` currently forwards a member answer to `Store`, which writes the current answer and append-only event. The event already has resulting work-item references, but it does not describe output types or discovery writes. `Factory::file_agent_result` validates structured decisions before `Store::file_decisions`; the store deduplicates open decisions by project, kind, and subject and appends evidence. Discovery writes use `DiscoveryBatchOperation` and one validated database transaction. See proposal.md for the motivation and the spec deltas for observable behavior.

The `workflow-gates` change adds `direction` decisions whose answers resume or stop attempts. Propagation must leave those decisions to gate handling. Workflow gates do not change the answer action contract for other decision kinds.

## Goals / Non-Goals

**Goals:**

- Give each eligible answer an explicit typed action and durable output record.
- Apply answer, output writes, and output references in one transaction.
- Run a useful reconciliation check with deterministic rules and no model, sandbox, or worker fleet.
- Keep semantic interpretation behind a replaceable core port.

**Non-Goals:**

- Running generated code or tests during reconciliation.
- Automatically editing repository files or deploying an answer.
- Resuming `direction` decisions or changing workflow gate checkpoints.
- Guessing product facts from unstructured answer text.

## Decisions

### 1. Make propagation a typed answer command in `Factory`

Extend the member answer input with an explicit action: `spec_change`, `code_fix`, `discovery_batch`, or `none`. `clarification` remains a stored answer outcome for internal classification when the member omits an action, but members cannot submit it. `Factory` validates the action against the decision kind and its project, constructs the output draft, and invokes one store command. A missing action becomes a `clarification` board work item, not an inferred write; for `default-applied`, this also creates clarification work. Explicit `none` records a no-action outcome for every decision kind. `direction` still only accepts `none`, based on the decision kind; the workflow-gates answer path retains its existing `proceed` or `stop` verdict and owns resumption.

This keeps classification deterministic and auditable. A model may suggest a typed action before a member answers, but the member's submitted action is the authority. Rejected alternative: infer action and discovery fields from answer prose. That would make retries and outcomes depend on unstable interpretation and could turn an answer into an unintended product change.

### 2. Store typed output references on the answer event

Replace the ambiguous `resulting_work_item_ids` list with typed `produced` records: board item references, discovery entity references, and an explicit no-action marker. Persist the action, its normalized input, answer event, produced writes, and produced references together. Use a unique propagation key derived from the answer event id and output ordinal. A repeated command returns the event's stored result; it does not replay writes.

The store command must lock the open decision and reject an already answered decision. Since one answer closes once, correction creates a new linked decision. New outputs reference the superseded output ids; the old event and output remain immutable. Gate answers are not idempotent on retry. Rejected alternative: update earlier work items in place. That would erase what the earlier answer produced and make answer history misleading.

The repository uses one schema batch and the existing `SCHEMA_VERSION` marker. Add columns without defaults, drop the obsolete `resulting_work_item_ids` column, and do not backfill old answer rows. Keep the append-only event model and record produced references in the event payload or a linked output table in that schema batch.

### 3. Reuse board items and discovery batch operations

Create spec-change, code-fix, and internally classified clarification outputs as ordinary work items in the project's non-auto-start stage. They include the source decision and answer ids in their structured provenance and clear instructions. Member-submitted `clarification` and `discovery_batch` actions are rejected in this group. No answer writes project repository files, starts an attempt, or deploys an app.

Discovery actions carry validated `DiscoveryBatchOperation` values. Refactor the existing batch validator so the answer transaction can apply those operations within its transaction, then return the created or updated discovery record ids. Actor attribution comes from the authenticated answer subject. The resulting revision remains unapproved until a member uses the existing approval action.

Rejected alternative: store a second propagation queue and apply outputs later. A queue is not needed for this bounded change and would make the answer event temporarily claim a result that has not been applied. If a later external adapter requires asynchronous work, it can use the persisted idempotency key.

### 4. Bound deterministic reconciliation and expose an optional agent port

Define typed `SpecSignal` and `ImplementationSignal` inputs. The first deterministic rule reads explicit `workbench:required-file <relative-path>` markers from the rendered `SPEC.md` snapshot committed before generation and checks each normalized path against the generated file inventory. Marker parsing skips fenced code, accepts spaces or tabs after the keyword, and ignores trailing `#` comments. Paths must be relative file paths of at most 200 characters. Reject absolute paths, parent traversal, empty paths, and directory paths with a warning. A missing required file is a conflict. Symlinked files count as present. The rule does not parse arbitrary prose or execute the application. It evaluates required-file and generated-file signals; semantic signals remain unsupported unless an optional assessor handles them. File `spec-conflict` decisions with a subject key derived from project and signal identifiers; route them through `file_decisions` so repeated checks append evidence under the existing open-decision dedupe key.

Add a `Reconciler` port in `workbench-core` that accepts the signals and returns structured conflicts. The deterministic adapter handles the required-file comparison. A future model adapter may assess ambiguous prose, but its result must use the same validated conflict type and filing path. With no model configured, unsupported comparisons produce no decision. Run reconciliation after `settle_attempt` and cap it at five seconds. This keeps reconciliation out of the attempt's main work while bounding the time a dispatch worker remains occupied. A timeout or reconciliation error is logged and does not change the successful attempt.

Do not append identical evidence from the same attempt when it is already the latest evidence row. Do not update the decision timestamp when filing adds no evidence. If a member answers a `spec-conflict` with `none`, suppress future filing for that subject in the project because the member accepted the finding. Any other answer permits filing again when a later attempt still lacks the required file. Keep an open conflict open when a later attempt adds the file; resolving the decision remains a member action.

Rejected alternatives: use `Agent::generate` to infer conflicts from the entire repository, or execute tests in an isolated sandbox. The first couples review to generation; the second depends on sandbox infrastructure outside this slice.

### 5. Keep surface behavior behind `Factory`

HTTP answer routes pass the typed action and return the stored answer event with produced references. Preserve the existing HTTP-only human answer boundary. Do not add MCP answer tools. If reconciliation is exposed to a caller, register it through the shared operation registry and have the handler call `Factory`; adapter selection remains in wiring. The attempt lifecycle may invoke the same Factory method after success without adding surface-specific logic.

### 6. Keep adjacent workflow-gates work composable

Add no `direction` handling to propagation and no attempt state changes. Verify the final answer contract against the in-progress `workflow-gates` specs before implementation: its `direction` verdict and attempt continuation must remain unchanged, while non-gate answers may include propagation actions. Land the answer-event and transaction contract in one reviewable group so the two changes do not define competing answer formats.

## Risks / Trade-offs

- **Typed actions increase answer payload size** → enforce existing size limits and validate each action before opening the store transaction.
- **A required-file check can report false conflicts** → compare normalized file paths, require evidence, and route each result through the existing dedupe key.
- **Discovery batch reuse can widen the store refactor** → keep the extracted transaction helper private and test both existing batch calls and answer propagation.
- **A correction can leave obsolete work visible** → link new outputs to superseded outputs and retain earlier events; let normal board actions resolve obsolete items.
- **The deterministic reconciler has narrow coverage** → log which signal types it evaluated and leave unsupported semantic comparisons to the optional port.

## Migration Plan

Use one schema batch and bump the schema marker. The fresh-database path is authoritative; do not backfill old answer rows or read legacy event shapes. Deploy the application with the new schema as one release. Rollback uses the prior image and a database snapshot.
Legacy answer events with NULL propagation fields are unsupported; use a fresh database rather than backfilling them.

## Open Questions

None. The answer action vocabulary, `direction` behavior, deterministic comparison boundary, and reconciliation timing are resolved above.
