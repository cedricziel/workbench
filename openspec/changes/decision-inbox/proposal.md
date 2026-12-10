# Proposal

## Why

Agents surface choices and specification mismatches in prose, where they are easy to repeat and hard to resolve. Decisions need to live beside the work they affect, with org members able to review changed items and record answers once.

## What Changes

- Add durable decisions as a work-item kind on project boards, with structured evidence, options, defaults, blocking level, audience, affected work, and answer state.
- Require agent results to return schema-validated `decisions[]` and `spec_mismatches[]`; file and deduplicate them by project and subject.
- Add an org decision inbox, change digest, single and bulk answer actions, and an append-only decision log.
- **BREAKING**: Define decision payloads and answer operations in the shared operation registry without compatibility aliases or legacy payloads.
- Keep gate decisions compatible with this record and answer path; implementing workflow gates remains out of scope.

## Capabilities

### New Capabilities

- `decision-inbox`: Decision records, agent filing and deduplication, org inbox and digest, and member answers.

## Impact

- **Code**: `workbench-core` decision domain, filing and answer ports, factory pipeline and `api.rs`; adapters' agent result schema; server HTTP/MCP/chat/UI; Postgres store.
- **Security**: Existing actor-resolved org membership checks scope every read and write; foreign org resources resolve as `404`.
- **Out of scope**: Workflow gate execution, answer propagation into specs/code/discovery, customer sheets and data intake, automatic spec reconciliation, and digest scheduling beyond an on-demand changed-since-last-look view.

## Decisions for review

- Store decisions as board work items with decision-specific fields, not separate rows linked to cards.
- Let any org member answer member-audience decisions; reserve admin/owner-only behavior for later policy.
- Dedupe open records by project plus scenario/discovery identifier, otherwise normalized question and kind; append duplicate evidence.
- Show a digest on inbox reads based on the decision versions each member has seen; do not send scheduled notifications.
- Bulk-answer only homogeneous `wording-drift` approvals and `default-applied` acknowledgments, atomically, with a per-item result.
- Accept agent-emitted mismatches as evidence-bearing candidates; do not claim independent reconciliation detection in this slice.
