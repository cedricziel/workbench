# Tasks

## 1. Decision domain and persistence (PR 1)

- [ ] 1.1 Add decision kinds, evidence, options, audience, blocking, affected-record, answer, and log domain types; verify unit tests cover valid and invalid combinations.
- [ ] 1.2 Extend board storage with decision-specific fields, evidence references, org/member inbox cursors, and append-only answer events; verify fresh-store tests cover constraints and retrieval.
- [ ] 1.3 Add atomic Store and Factory methods to file, deduplicate, list, and answer decisions; verify tests cover evidence merge, answered recurrence, and rollback.
- [ ] 1.4 Add actor-scoped inbox and answer operations to the shared registry and HTTP handlers; verify contract tests cover OpenAPI and `404` for another org.
- [ ] 1.5 Add the per-member changed-since-last-look cursor and decision read models; verify tests cover unchanged second reads and independent member cursors.
- [ ] 1.6 Add single and bulk answer validation, audit logging, and role checks; verify tests cover valid answers, atomic invalid batches, and member access.
- [ ] 1.7 Document decision record and API behavior in architecture docs; verify documented field names match API schemas.
- [ ] 1.8 Verify PR 1 with `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and focused persistence/API tests.

## 2. Agent results and filing (PR 2)

- [ ] 2.1 Extend the agent result schema and prompt contract with `decisions[]` and `spec_mismatches[]`; verify schema tests cover required fields and rejected answer fields.
- [ ] 2.2 Validate agent results before filing and link each entry to its attempt; verify tests cover both arrays, malformed entries, and all-or-nothing filing.
- [ ] 2.3 Implement project-and-subject deduplication with evidence append; verify tests cover scenario id, discovery id, normalized-question fallback, and project isolation.
- [ ] 2.4 Add chat guidance and result cards for decisions and mismatches; verify chat tests prove agents file but never answer decisions.
- [ ] 2.5 Verify PR 2 with `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and focused agent/chat tests.

## 3. Org inbox and board experience (PR 3)

- [ ] 3.1 Add the org inbox UI grouped by blocking level and kind, with changed markers; verify UI tests cover empty, unchanged, and changed inbox states.
- [ ] 3.2 Render decision work items on project boards with evidence, affected work, options, defaults, and answer state; verify board tests cover decision and ordinary cards together.
- [ ] 3.3 Add single answer controls and homogeneous bulk actions for wording drift and applied defaults; verify UI/API tests cover success and atomic rejection.
- [ ] 3.4 Add decision history reading for agents through the declared registry surface; verify MCP contract tests cover scoped access and recorded answers.
- [ ] 3.5 Update architecture and verify-skill documentation for the inbox flow; verify the documented scenario matches the UI and API.
- [ ] 3.6 Verify PR 3 with `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, focused UI/API tests, and the decision inbox smoke path.

## 4. Integration

- [ ] 4.1 Run `cargo test --workspace` and the repository behavioral verify skill; verify HTTP, board, chat, persistence, and MCP all use the same decision records.
- [ ] 4.2 Run `openspec validate decision-inbox`; verify the change reports valid without warnings.
