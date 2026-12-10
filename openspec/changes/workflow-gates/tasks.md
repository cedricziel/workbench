# Tasks

Each implementation group is one reviewable PR and should stay below 500 changed lines. Keep test-first behavior changes and their tests in the same group.

## 1. Gate storage and schema (PR 1)

- [x] 1.1 Add failing store tests for default org policy, nullable project overrides, locks, and effective settings; verify they fail before implementation.
- [x] 1.2 Add gate policy and project override records to the Store ports and Postgres schema batch; use `ADD COLUMN IF NOT EXISTS`, bump `SCHEMA_VERSION`, and verify fresh schema plus marker-row rerun tests.
- [x] 1.3 Add durable attempt checkpoint and gate-to-decision linkage storage; verify waiting state, deployment checkpoint, and decision linkage survive reconnect.
- [x] 1.4 Add store transactions for opening a gate and answering it; verify answer and attempt transition commit atomically and invalid or duplicate answers roll back.
- [x] 1.5 Update attempt claim indexes and active-attempt queries; verify waiting attempts are not claimable but continue to reserve their project.

## 2. Factory gates and continuation (PR 2)

- [x] 2.1 Add failing Factory tests for each gate checkpoint, disabled defaults, sequential gate order, and `proceed` or `stop` verdicts; verify they fail before implementation.
- [x] 2.2 Resolve org policy and project overrides in Factory; verify locked and inherited values select the expected gates.
- [x] 2.3 Pause after spec writing or staged deployment by creating a blocking `direction` decision; verify its audience, blocking level, options, attempt link, and awaiting stage.
- [x] 2.4 Resume from the saved checkpoint after `proceed` and stop after `stop`; verify completed generation, build, and staging work is not repeated.
- [x] 2.5 Preserve awaiting attempts across recovery and wake the queue after an answer; verify restart, answer, and subsequent attempt ordering.

## 3. HTTP and MCP surfaces (PR 3)

- [x] 3.1 Add failing route and registry tests for org policy, project overrides, and effective gate reads; verify they fail before implementation.
- [x] 3.2 Register and implement `GET/PATCH /api/orgs/:org_id/workflow-policy` and `GET/PATCH /api/projects/:id/workflow-gates`; verify role checks, lock conflicts, validation, and inaccessible-org `404` responses.
- [x] 3.3 Add `get_workflow_gates` to the shared operation registry; verify HTTP and MCP return the same effective configuration and foreign projects expose no values.
- [x] 3.4 Extend the existing decision answer operation for gate verdicts; verify it returns the updated attempt, rejects invalid verdicts, and remains absent from MCP.
- [x] 3.5 Verify OpenAPI shapes and the exact MCP tool inventory for these operations.

## 4. Console policy and gate decisions (PR 4)

- [x] 4.1 Add failing console tests for org policy roles, inherited project settings, locks, and waiting attempts; verify they fail before implementation.
- [x] 4.2 Add org policy controls for owners and admins and project override controls for members; verify effective values and lock states render correctly.
- [x] 4.3 Show gate, attempt, audience, and verdict controls in the inbox and project board; verify member controls are hidden for operator-review decisions.
- [x] 4.4 Verify proceed and stop actions use the existing decision answer route and refresh the attempt state.

## 5. Verify flow and documentation (PR 5)

- [ ] 5.1 Document gate policy, overrides, awaiting stages, answer roles, recovery, and the staged-candidate preview limitation; verify docs match the implemented routes and payloads.
- [ ] 5.2 Update the verify skill with a smoke path for an enabled gate, inbox decision, proceed, and stop; verify the documented steps run against the current deploy path.
- [ ] 5.3 Run focused Rust, API, MCP, and console checks plus `openspec validate workflow-gates --strict`; record commands and outcomes in the PR.

## Workflow follow-up

- Archive `workflow-gates` only after all implementation PRs are reviewed and merged. Verify `openspec status --change workflow-gates` and the archived specs after archive.
