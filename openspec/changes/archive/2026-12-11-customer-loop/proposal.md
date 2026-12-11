# Proposal

## Why

Workbench can store decisions for customers, but customers cannot answer them without an org account, and the factory has no bounded way to collect sample data and report missing fields. Customer questions and data gaps therefore stop at the org inbox instead of producing useful, attributable input.

## What Changes

- Add project customer contacts with a preferred language and issue expiring signed links to snapshots of customer-audience decisions.
- Render each sheet through a translator port. The default adapter returns source text unchanged, so the feature works without a model.
- Accept a customer's option or plain-text answer through a public sheet route and record it through the existing decision answer path with an external actor attribution.
- Add bounded CSV intake against a member-authored field profile. File a `data-gap` decision for each required field absent from the CSV header; do not execute imports or infer mappings.
- Add authenticated MCP reads for customer sheets and intake status. Keep public link answers HTTP-only.
- Treat all customer answers and uploaded data as untrusted plain text. Enforce size, format, expiry, authorization, and rate limits.

## Capabilities

### New Capabilities

- `customer-loop`: Manage customer question sheets, language preferences, external answers, and deterministic data-gap intake.

### Modified Capabilities

- `decision-inbox`: Add customer-question and data-gap decisions, the `customer` audience, and answers attributed to an external sheet actor.
- `authentication`: Permit only the signed customer sheet read and answer routes without a person session.
- `persistence`: Store customer contacts, immutable sheet membership, expiring link state, intake profiles, and intake results.
- `api-contract`: Add member-managed customer sheet and intake operations plus the public sheet read and answer routes.
- `mcp-surface`: Add authenticated customer-sheet and intake-status reads without adding answer tools.
- `kanban-console`: Show customer contacts, sheet status, and data-gap decisions in project context.

## Impact

Core changes add customer-loop domain types and Factory operations, a translation port, and Store methods. The Postgres store adds fresh-schema records for contacts, sheets, signed-link hashes, and intake submissions. HTTP adds protected management routes and narrowly public sheet routes. MCP exposes read-only status. The console adds contact, sheet, and intake controls. No model, worker fleet, sandbox, external delivery service, or import execution is required.
