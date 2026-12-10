# Tasks

Each implementation group is a separate reviewable PR, expected to stay below roughly 500 changed lines. Complete and merge each group before starting dependent groups.

## 1. Decision storage and schema (PR 1)

- [x] 1.1 Add decision-specific work-item fields and constraints to the fresh database schema; keep the project and board ownership constraints.
- [x] 1.2 Add append-only answer events and per-org/member decision seen versions in the same schema; do not add a migration or dual-read path.
- [x] 1.3 Add store-level atomic filing, evidence append, answering, history read, and bulk-answer transactions.
- [x] 1.4 Add store tests for restart persistence, cross-project/org constraints, deduplication uniqueness, and bulk rollback.

## 2. Domain and attempt result parsing (PR 2)

- [x] 2.1 Add decision kinds, audiences, evidence, options, defaults, blocking levels, answer state, and answer event domain types.
- [x] 2.2 Define the core agent result contract and strict `AgentResult::from_json` parser for required `decisions[]` and `spec_mismatches[]`; reject answer fields and malformed entries.
- [ ] Follow-up: The first agent adapter that parses model output must call `AgentResult::from_json`, include the contract in a constant, delimited system section, and add an adapter test for the contract and parsed result.
- [x] 2.3 Validate both arrays before any filing, link entries to their source attempt, and file via the Factory and Store ports.
- [x] 2.4 Implement project-scoped subject deduplication, evidence append, and answered-record recurrence links; test scenario id, discovery id, normalized-question fallback, and project isolation.

## 3. HTTP inbox and answer routes (PR 3)

- [x] 3.1 Register and implement inbox and decision-history reads with actor-resolved org checks and per-member seen-version updates.
- [x] 3.2 Register and implement single answers with option/free-text validation and append-only actor attribution.
- [x] 3.3 Register and implement homogeneous atomic bulk actions for `wording-drift` approval and `default-applied` acknowledgment, including a documented item limit and per-item results.
- [x] 3.4 Verify OpenAPI schemas, status codes, inaccessible-org `404` behavior, and atomic invalid-request behavior.

## 4. MCP read tools (PR 4)

- [x] 4.1 Add `get_decision_inbox` and `get_decision_history` through the shared operation registry with transport actor context and matching schemas.
- [x] 4.2 Keep filing on the attempt-result path and keep single/bulk answer operations HTTP-only.
- [x] 4.3 Verify the exact registry-derived inventory, tool metadata, cross-transport parity, and foreign-org behavior.

## 5. Console inbox and board cards (PR 5)

- [x] 5.0 Expose decision detail fields for the console.
- [x] 5.1 Add the org-scoped Decision Inbox destination after Chat; support inbox access without a selected project.
- [x] 5.2 Render decisions on project boards and show evidence, options, defaults, affected work, provenance, and answer state in detail.
- [x] 5.3 Add the changed digest markers, single answer controls, and permitted homogeneous bulk actions.
- [x] 5.4 Verify empty, changed, unchanged, answered, inaccessible, and project-navigation states.

## 6. Verify flow and documentation (PR 6)

- [ ] 6.1 Update architecture/API documentation and the verify skill with the decision fields, routes, MCP reads, and answer restrictions.
- [ ] 6.2 Add the decision inbox behavioral smoke path covering structured filing, deduplication, changed digest, a human answer, and history.
- [ ] 6.3 Run the documented focused checks for the changed surfaces and `openspec validate decision-inbox --strict`.
