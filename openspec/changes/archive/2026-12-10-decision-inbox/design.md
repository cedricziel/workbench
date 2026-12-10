# Design

## Context

`Org` and `Membership` provide authenticated actors and actor-resolved `404` behavior. `WorkItem` and `Board` already provide per-project ordered cards. `Factory` owns behavior, and `crates/workbench-core/src/api.rs` is the single operation registry used to derive HTTP, OpenAPI, MCP, and chat exposure. Attempts record stages and work-item links; product discovery pins a revision and commits `SPEC.md` during `specifying`.

See proposal.md for motivation and specs/decision-inbox/spec.md for observable behavior.

## Goals / Non-Goals

**Goals:**

- File machine-readable agent output into durable board decisions.
- Give members one org-scoped inbox and auditable answer path.
- Make a future workflow gate use the same decision and answer model.

**Non-Goals:**

- Implementing gate stages or gate policy.
- Propagating answers into specs, source code, or discovery records.
- Customer-facing sheets, data intake, or automated spec reconciliation.
- Sending scheduled digest notifications.

## Decisions

### 1. Store a decision as a work item kind

Add decision-specific fields to the existing work-item representation and use its project and board identity. This preserves the board as the place where work is seen and lets `affects` point to dependent work. Do not create a second decision table linked to a card: that would split lifecycle and duplicate board identity. Store append-only answer events separately as a decision log because one work item can have one current answer but audit history must retain every answer action.

### 2. Keep the decision model gate-ready without implementing gates

Represent `kind`, `blocking`, `audience`, and answer state independently. Gate verdicts can later answer a blocking `direction` decision through the same operation. This slice adds no `awaiting_*` attempt stages, gate configuration, or gate policy.

### 3. Accept structured results at the agent boundary

Extend the agent result contract with `decisions[]` and `spec_mismatches[]`. The contract and strict parser live in core; a future model adapter must call `AgentResult::from_json` and include the contract in a constant, delimited system section, with an adapter test. Persist the parsed result on its attempt immediately after generation. Validate every entry and all project references before writing any entries, then file through `Factory` and the `Store` port in one transaction. Invalid results are retained on the attempt, logged with their array and index, and skipped without failing an otherwise good attempt. A mismatch is an agent-reported candidate tied to a scenario and evidence; this slice does not independently compare test assertions with specifications.

### 4. Dedupe open records by project and subject

Use a scenario id when the entry identifies one, otherwise a discovery-record id, otherwise a canonicalized question. Every subject includes the decision kind, including scenario and discovery subjects, and the normalized subject is stored as a SHA-256 hex digest so input length cannot exceed index limits. Scope the uniqueness key to project, kind, and open state. Repeated evidence is appended to the existing record. Answered records are not reopened; a later recurrence creates a new record linked to the prior decision. Project scope prevents identical subjects in separate projects from sharing state.

### 5. Any org member may answer member-audience decisions

Use the existing actor-resolved membership checks for all inbox and answer operations. Any org member can answer `member`-audience entries; the current membership model does not identify a product-owner role. Owner/admin-only answers would block ordinary members without a policy basis. `end-customer` and `operator` audiences are records only in this slice and are not answerable through these member operations.

### 6. Bulk answers are typed, homogeneous, and atomic

Support bulk approval only for `wording-drift` and acknowledgment only for `default-applied`. Reject mixed kinds or invalid members as one failed transaction and return the offending ids. Return one per-id result for successful batches. This avoids silently applying a partial decision set. Single answers accept a listed option or free text and answer one decision.

### 7. Digest tracks each decision version a member has seen

Store one `decision_seen` row per org, member, and decision. Compare `seen_updated_at` with the decision's `updated_at`; a missing row or any unequal timestamp means the decision changed. An inbox read with `mark_seen=true` upserts the exact decision versions it returned. The HTTP GET uses `true`. MCP reads use `false` so an agent cannot clear a member's changed marker. Answered decisions appear in `answered_since_last_look` when a member previously saw a different version. The read then marks those returned versions seen.

Use READ COMMITTED for inbox reads. Persist the timestamp returned by each query rather than a later wall-clock value, so a change committed after the read remains changed on the next read. Use `ON CONFLICT DO UPDATE` for seen rows so concurrent reads by one member do not fail. Compare timestamps for equality, not ordering, because the digest tracks versions rather than elapsed time. Do not filter decisions by their creation timestamp; application and database clocks can differ.

Write decision timestamps with database time. Filing, deduplication updates, and answers use `now()` so app clock skew cannot hide a change. Use on-demand reads rather than scheduled delivery.

### 8. Use the existing operation registry and keep answers HTTP-only

Declare inbox reads and answer writes in `api.rs`; registry entries drive HTTP/OpenAPI and MCP where appropriate. Expose `get_decision_inbox` and `get_decision_history` as org-member-scoped read tools. Agent filing occurs only through validated attempt results, so there is no separate MCP filing tool. Keep answer operations HTTP-only, matching discovery approval: a model must not answer its own decision. Chat presents structured decision cards from the same records.

### 9. Resolve unspecified contract details

Use `GET /api/orgs/:org_id/decision-inbox`, `GET /api/orgs/:org_id/decisions/:decision_id/history`, `POST /api/orgs/:org_id/decisions/:decision_id/answer`, and `POST /api/orgs/:org_id/decision-answers` for the inbox, audit read, single answer, and bulk answer. This follows the existing org-scoped routes and gives each registry entry one stable operation. Add only two MCP tools: the inbox and history reads; agent output is filed by the pipeline and human answers remain HTTP-only.

Use the decision kinds `direction`, `wording-drift`, `default-applied`, and `spec-mismatch`, and the audiences `member`, `end-customer`, and `operator`. Only `member` decisions are answerable by org members in this slice. `spec-mismatch` is a candidate kind whose evidence comes from the agent; the factory does not independently compare specifications. Seen versions are keyed by org, authenticated subject, and decision. These choices keep the contract concrete while preserving the proposal's reviewed decisions.

Blocking levels are the ordered enum `blocks-work`, `blocks-release`, and `informational`; inbox groups use that order. `default-applied` entries require a `default_applied` value, `direction` entries require at least one option, and option values are unique within an entry. Agent field lengths are capped during validation. Answers are limited to 4,000 bytes. A single answer can reference at most 50 distinct work items from its project, and cannot reference its own decision. A valid decision payload is persisted before filing so a later build or deploy failure does not discard relevant questions.

## Risks / Trade-offs

- **Decision-specific board fields expand work-item storage** → keep shared title, description, priority, labels, assignee, and stage semantics; validate fields by kind and create decisions in a non-auto-start stage.
- **Agent output can be malformed or overconfident** → validate atomically, retain provenance/evidence, and show entries as questions or mismatch reports rather than treating them as answers.
- **An update can commit during an inbox read** → store the timestamp returned with each decision, so the newer version remains changed on the next read.
- **Bulk requests can become too large** → impose a documented item limit and return a clear validation error before mutation.

## Migration Plan

Use the fresh-database upgrade path required by the repository: change the work-item schema directly without backfill or dual reads. Deploy the application with the new schema as one release. Rollback uses the prior image and database snapshot; no compatibility layer is added.

## Open Questions

None. Product choices from the factory-design document are captured in the proposal's Decisions for review section.
