# Proposal

## Why

Decision answers currently close inbox items and append an answer event, but they do not create the work needed to apply the answer. The factory also has no independent check that compares product specifications with implementation signals, so conflicts depend on an agent reporting them first.

## What Changes

- Route eligible answers through `Factory` so one accepted answer creates its declared result: a spec-change work item, a code-fix work item, or a discovery batch write.
- Record typed produced references on the answer event and make retries idempotent; define re-answer and supersede behavior without reopening an answered decision.
- Add a reconciliation operation that compares available spec and implementation signals and files deduplicated `spec-conflict` decisions when deterministic rules find a conflict.
- Define an agent port for classifications that require semantic interpretation. Keep the default implementation deterministic and runnable without a model, sandbox, or worker fleet.
- Leave `direction` decisions and gate answer resumption to `workflow-gates`.
- **BREAKING**: Replace answer result-reference payloads and answer event shapes with the typed propagation result; use the fresh-database schema path without compatibility aliases or data migration.

## Capabilities

### New Capabilities

- `decision-propagation`: Apply eligible answers to board work or discovery records and reconcile specification and implementation signals.

### Modified Capabilities

- `decision-inbox`: Record propagation output and define answer, retry, and supersede behavior.
- `work-board`: Create linked spec-change and code-fix items from propagated answers.
- `product-discovery`: Apply answer-derived discovery operations through the existing atomic batch contract.

## Impact

- **Core**: `Factory`, decision domain types, `Store` ports, `store/decisions.rs`, discovery batch operations, and a deterministic reconciliation boundary.
- **Persistence**: Answer output references and reconciliation provenance use one schema batch and version marker update; no migration or dual reads.
- **Surfaces**: Existing HTTP answer action reports produced work. Reconciliation is a Factory operation invoked by the attempt lifecycle or an explicit surface operation, without surfaces choosing adapters.
- **Limits**: This change does not add sandboxes, code workspaces, a worker fleet, or a model requirement. Semantic conflict detection stays behind an agent port.
