# Tasks

Each group is one reviewable PR and must stay below 500 changed lines. Land each group before starting dependent groups.

## 1. Propagation domain and persistence (PR 1)

- [x] 1.1 Add failing domain and store tests for typed produced references, explicit no-action output, single-answer locking, and repeated propagation; verify each fails before implementation.
- [x] 1.2 Add answer action and produced-reference types plus the fresh-schema batch and version bump; verify schema marker reruns and fresh database initialization.
- [x] 1.3 Add one atomic Store command that inserts board-item drafts with the answer and event; verify injected output failures leave the decision open with no event or work item.
- [x] 1.4 Add store tests for idempotent retry, project-scoped outputs, append-only events, and direction no-action; verify the persisted history returns identical produced references.

## 2. Factory answer classification and board outputs (PR 2)

- [ ] 2.1 Add failing Factory tests for `spec_change`, `code_fix`, missing-action clarification, and direction exclusion; verify each fails before implementation.
- [ ] 2.2 Classify answer actions against decision kind and map valid actions to ordinary non-auto-start work-item drafts; verify invalid action-kind pairs make no store call.
- [ ] 2.3 Return typed produced item references from the answer response and history; verify HTTP route and OpenAPI tests report the same stored result.
- [ ] 2.4 Add work-board tests for source decision and answer provenance, non-auto-start placement, and no attempt creation; update the board contract docs.

## 3. Atomic discovery propagation (PR 3)

- [ ] 3.1 Add failing store tests for typed persona, story, and job operations plus invalid-batch rollback; verify no discovery row changes before implementation.
- [ ] 3.2 Extract the private transaction-aware discovery batch helper and invoke it from answer propagation; verify existing discovery batch tests still pass.
- [ ] 3.3 Record the authenticated subject and produced discovery ids in the answer event; verify one transaction, expected actor, revision state, and returned references.
- [ ] 3.4 Document that answer writes do not approve discovery revisions; verify the existing approval route remains required.

## 4. Deterministic reconciliation (PR 4)

- [ ] 4.1 Add failing tests for matching and conflicting structured signals, unsupported semantic signals, and deduped repeated findings; verify they fail before implementation.
- [ ] 4.2 Define the `Reconciler` port, typed signal records, and deterministic adapter for `workbench:required-file` markers versus the generated file inventory; verify it runs with no model configuration.
- [ ] 4.3 Add a Factory reconciliation operation that files evidence-bearing `spec-conflict` decisions through existing decision deduplication; verify repeated findings append evidence to one open decision.
- [ ] 4.4 Invoke reconciliation after successful attempts and keep reconciliation errors from changing deployed state; verify attempt lifecycle tests and document supported signal pairs.

## 5. Surface contract and integration (PR 5)

- [ ] 5.1 Add failing HTTP and shared-registry tests for the typed action contract and answer output; verify invalid payloads fail without answering.
- [ ] 5.2 Update the HTTP answer operation and response schema; verify the route, OpenAPI shape, auth checks, and answer history.
- [ ] 5.3 Verify no MCP answer operation was added and any reconciliation operation calls Factory; check exact MCP inventory and adapter wiring boundaries.
- [ ] 5.4 Add focused end-to-end coverage for spec action, code-fix action, discovery batch, idempotent retry, correction, reconciliation, and unchanged workflow-gates proceed/stop behavior; run `openspec validate decision-propagation --strict`.
