# Design

## Context

Decisions are work items stored through `Store::file_decisions`; `Factory` owns their lifecycle, and `Store::answer_decision` currently records member answers and append-only events. Product discovery already has a typed, atomic `DiscoveryBatchOperation` path. The current authentication layer resolves only org members and operators. The decision-inbox contract uses `end-customer` as an audience, while the customer-loop request names `customer`.

The in-progress `workflow-gates` change reuses decision answers for gate verdicts. The separate `decision-propagation` plan adds typed answer actions and produced references. Customer answers must use that eventual answer command and result shape without changing gate verdicts or adding a second answer record. See proposal.md for the motivation and the spec deltas for observable behavior.

## Goals / Non-Goals

**Goals:**

- Let an org member issue one revocable, expiring sheet link to one customer's decision snapshot.
- Attribute customer answers to a contact and sheet without inventing a verified identity.
- Keep public access separate from org sessions, MCP, and member-only operations.
- Detect missing CSV fields with a deterministic parser and existing decision deduplication.
- Keep the feature useful with a passthrough translator and no external execution service.

**Non-Goals:**

- Customer signup, guest accounts, OIDC provider setup, email delivery, or document comments.
- Model-based translation, answer classification, or field mapping in this slice.
- Running customer files through generated code, an import, a sandbox, or a worker.
- Applying customer free text directly to discovery or code.

## Decisions

### 1. Use `customer` as the canonical audience

Rename the stored `end-customer` audience to `customer` in the fresh schema path. This follows the requested contract and keeps the value short in decision payloads. No alias, dual read, or migration is added. Member answer routes continue to accept only `member` decisions. Customer answers use sheet authorization.

Rejected alternative: keep `end-customer` and treat `customer` as UI wording. That would make the requested machine-readable audience unavailable and force every customer-scope check to translate between two names.

### 2. Store contacts, sheet snapshots, and link state

Add project-scoped customer contacts with a required preferred language tag, defaulting to `en` when a member does not provide one. A sheet captures the contact language and up to 50 eligible customer decisions when created. Store decision ids and the source question, option, and default text as a snapshot so later edits do not change what the link displays.

Issue a seven-day URL-safe token containing the sheet id, expiry, random nonce, and an HMAC-SHA-256 signature. Use `WORKBENCH_CUSTOMER_LINK_SECRET` as the signing key. Store only a digest of the complete token, plus its sheet id, expiry, revocation state, and rate-limit counters. Return the raw token only at sheet creation or link replacement. Revoke a link by marking its row revoked. Key rotation invalidates outstanding links; members can issue replacements.

Rejected alternative: use an OIDC guest or invite. A guest identity adds account lifecycle, provider configuration, and org membership rules to a flow that needs access to one sheet only. Rejected alternative: use a stateless signed URL with no persisted state. That cannot support revocation or the per-link request limit.

### 3. Treat link access as a capability for one sheet

Only the three public routes for reading a sheet, answering one decision on it, and submitting an optional CSV accept the signed token. The token grants no project, org, inbox, MCP, or other sheet access. Public errors for unknown, expired, malformed, or revoked links use `404` to avoid confirming a sheet. Set `Referrer-Policy: no-referrer`, do not load external assets on the sheet page, and redact the token from request logs, traces, and errors.

Count at most 60 public requests per link in a rolling hour. Reject a repeated answer with conflict. Enforce the limit in stored state so requests across processes share the same count. Do not trust a caller-supplied contact id, project id, actor, or decision id; resolve those values from the token's stored sheet and snapshot.

Rejected alternative: put the token in a query parameter or browser local storage. A path token is easy for the route to scope, and the sheet page does not persist it after the request. Both forms remain bearer credentials, so logging and referrer controls are still required.

### 4. Keep translation behind a core port

Add a translation port that accepts the source strings, source language `en`, and the contact's target BCP 47 tag. Its default adapter returns the source text unchanged and marks the result as passthrough with source language `en`. The HTTP and console layers call Factory, which selects the adapter in wiring. A later model adapter can translate the same structured strings without changing sheet storage or routes.

Do not translate answers before storing them. Save the original customer text as the decision answer. The sheet may show that answer as entered. No real model or translation credentials are needed in this change.

Rejected alternative: translate in the browser or route handler. That would put translation credentials or adapter choice at a surface boundary. Rejected alternative: label passthrough text as the requested language. That would claim a translation Workbench did not perform.

### 5. Reuse the answer path and keep action contracts intact

The public answer handler validates the link and sheet membership, then calls the same Factory answer operation used by member answers. Add a typed actor context for `CustomerSheet { contact_id, sheet_id }`; derive it from stored link state, never from the body. Preserve the answer payload, typed action, and produced-reference contract from `decision-propagation`. Gate `direction` answers remain owned by `workflow-gates` and cannot be placed on customer sheets.

The public request contains only a listed option or plain text. The Factory supplies the explicit no-action form permitted by the eventual propagation contract. It does not infer a discovery write, spec change, or code fix from customer prose. A later member can review the answer and take a separate action under that contract.

Rejected alternative: write an answer row directly from the HTTP handler. That would bypass answer validation, event history, and the same-decision locking in the Store. Rejected alternative: map customer prose to discovery mutations. The answer contract requires explicit typed actions and does not permit the factory to infer product facts from text.

### 6. Make data intake a bounded header check

An org member defines a project intake profile with up to 100 normalized required field names. A sheet may capture a reference to that profile. Accept one UTF-8 CSV upload of at most 2 MiB per submission. Parse the header and count at most 10,000 data rows and 128 columns. Normalize header names by trimming whitespace and ASCII case-folding. Reject invalid CSV, duplicate normalized headers, invalid UTF-8, an empty file, or any exceeded bound.

Compare normalized headers with the profile. File one `data-gap` decision per missing field with a dedupe subject derived from the field name. Include the intake id, content digest, header, and row count in evidence. Store those summary fields and produced decision ids, then discard upload bytes and cell values. Do not map columns, retain a fixture, run an import, or call an agent.

Rejected alternative: infer a mapping from sample values. That requires a model or a project-specific import runtime and risks turning untrusted content into instructions. Rejected alternative: store the uploaded file for a future worker. Retention and delayed execution are outside this bounded slice.

### 7. Keep HTTP management and MCP reads behind Factory

Project members manage contacts, profiles, sheets, and revocation through authenticated HTTP operations that call Factory. The public sheet routes are dedicated HTTP handlers that also call Factory. Add read-only MCP operations for sheet and intake status through the shared registry. Never expose link issuance, token values, answer writes, or uploads through MCP.

Adapter selection stays in startup wiring. The console uses the same authenticated HTTP operations. It shows the raw link only after creation; later sheet reads expose metadata and answer state only.

Rejected alternative: add a public MCP transport or customer MCP identity. It would widen the token's scope beyond the one-sheet capability.

### 8. Keep data untrusted and bounded

Set answer size to the existing 4,000-byte decision limit. Reject HTML markup in answer bodies and display all stored content as escaped text. Treat CSV field values as inert bytes during parsing and discard them after checks. Apply the 2 MiB upload cap before parsing, the row and column limits during parsing, the 60-request link limit before reading sheet content, and strict body limits on JSON routes. Do not pass answers, headers, or cell values to any model or generated app.

Rejected alternative: sanitize arbitrary HTML. This feature has no rich-text use case, so accepting HTML creates a new content format and more parser behavior than plain text needs.

## Risks / Trade-offs

- **Signing-key rotation invalidates existing links** → record expiry in sheet metadata and let a member issue a replacement link.
- **A leaked link grants access until expiry or revocation** → scope it to one sheet, store revocation state, redact it from telemetry, and limit requests.
- **Passthrough does not meet the customer's language preference** → label the actual source language and keep a translator port for a later adapter.
- **Header comparison can report a field gap when names differ** → use explicit member-authored field names and normalization only; do not guess aliases.
- **Customer answers cannot directly change discovery** → retain them in decision history and require a separate explicit member action.
- **New audience and event actor fields alter persistence** → use the fresh-database schema path and deploy the schema and binary together.
- **A request cap can block a legitimate sheet** → set the documented limit to 60 requests per hour and return `429` with a retry interval.

## Migration Plan

Use the fresh-database schema path, replace `end-customer` with `customer`, and bump the schema marker in the same schema batch as the new tables and event actor fields. Do not add aliases, backfills, dual reads, or data migrations. Require `WORKBENCH_CUSTOMER_LINK_SECRET` before enabling sheet issuance. Rollback uses the prior application image with a database snapshot; do not run the new binary against a schema it does not understand.

## Resolved Defaults

- Audience value: `customer`.
- Customer account: no guest account and no new OIDC provider.
- Link lifetime: seven days; one revocable token per sheet.
- Sheet size: at most 50 decisions.
- Contact language: required BCP 47 tag, default `en`.
- Decision source language: `en` for this slice.
- Translation without a model: unchanged source text, reported as `en` passthrough.
- Customer answer attribution: contact id and sheet id; never a claimed verified identity.
- Customer answer propagation: use the decision-propagation answer contract with explicit no-action; never infer work from free text.
- Answer size: 4,000 UTF-8 bytes, matching decision-inbox.
- Public rate limit: 60 requests per link per rolling hour.
- CSV intake: UTF-8 CSV, 2 MiB, 10,000 data rows, 128 columns, and 100 required profile fields.
- Data retention: store the content digest, header, row count, and decision ids; discard file bytes and cells.
- Markup: reject HTML in submitted answers and render every stored string as text.
- MCP: authenticated reads only; no customer write operations or link values.

## Open Questions

None. The defaults above resolve customer identity, language fallback, link scope and lifetime, answer attribution, translation, data format, input limits, and retention for this slice.
