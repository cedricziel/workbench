# Tasks

Implement each numbered group as one reviewable PR with fewer than 500 changed lines. If a group grows past that limit, reduce its scope before implementation. Start this change after `workflow-gates` and `decision-propagation` land so customer answers use the final gate and propagation contracts.

## 1. Store and persistence (PR 1)

- [x] 1.1 Add store tests for project-scoped contacts, immutable sheet snapshots, link expiry and revocation, per-link rate limits, and intake summary retention; verify they fail before implementation.
- [x] 1.2 Add fresh-schema records and Store methods for contacts, sheets, signed-link digests, intake profiles, and intake summaries; verify schema initialization and project/org isolation on a fresh database.
- [x] 1.3 Add the canonical `customer` audience and `customer-question` and `data-gap` decision kinds; verify invalid audience and kind values fail validation and no `end-customer` alias remains.
- [x] 1.4 Extend the answer event actor context for external sheet attribution without changing the `decision-propagation` answer action or produced-reference contract; verify member and customer events share one decision history and repeated answers remain atomic.
- [x] 1.5 Add the Store transaction that files missing-field decisions with existing project/kind/subject deduplication; verify repeated intake does not create duplicate open gaps.

## 2. Factory and deterministic adapters (PR 2)

- [x] 2.1 Add Factory tests for contact language validation, sheet eligibility, snapshot creation, link authorization, answer attribution, and intake profile bounds; verify they fail before implementation.
- [x] 2.2 Add the translation port and passthrough adapter; verify output text remains unchanged and is labeled with source language `en` when no model adapter is configured.
- [x] 2.3 Add the signed-link service using `WORKBENCH_CUSTOMER_LINK_SECRET`; verify token tampering, expiry, revocation, single-sheet scope, and redaction behavior.
- [x] 2.4 Add Factory operations that create and read sheets, revoke links, answer through the shared decision path with explicit no-action, and read intake status; verify no surface selects an adapter.
- [x] 2.5 Add bounded CSV header inspection and Factory filing for `data-gap` decisions; verify invalid UTF-8, malformed CSV, duplicate normalized headers, size, row, and column limits reject without storing file bytes.

## 3. HTTP public sheet routes and MCP reads (PR 3)

- [x] 3.1 Add protected HTTP routes for contacts, sheets, link replacement and revocation, intake profiles, and intake results; verify OpenAPI schemas, actor checks, foreign-project `404` behavior, and that link tokens appear only in create or replacement responses.
- [x] 3.2 Add the public sheet read, answer, and CSV intake routes; verify valid links reach only their captured sheet, invalid links return `404`, rate limits return `429`, and customer answers do not change gate behavior.
- [x] 3.3 Add authenticated MCP reads for sheet and intake status through the shared operation registry; verify exact tool inventory, project scoping, and that read responses omit link tokens and uploaded file content.
- [x] 3.4 Add HTTP/MCP contract tests for OIDC mode and customer-link scope; verify only the three customer paths bypass person-session authentication and MCP rejects customer-link tokens.

## 4. Console (PR 4)

- [x] 4.1 Add project controls for customer contacts and language, customer sheet creation, one-time link display, revocation, and sheet status; verify a reopened sheet never reveals its token.
- [x] 4.2 Add intake profile and status views plus customer `data-gap` board detail; verify missing fields, intake evidence, and external answer attribution are readable to org members.
- [x] 4.3 Render all customer-supplied values as text and add console flow tests for empty, valid, expired, revoked, answered, and rate-limited sheets; verify no customer string runs as HTML.

## 5. Verify flow and integration docs (PR 5)

- [x] 5.1 Document customer link configuration, routes, token redaction, limits, passthrough translation, and CSV retention in the runtime and API docs; verify every documented route and environment name matches OpenAPI and configuration.
- [x] 5.2 Extend the verify skill with a customer-loop smoke path covering contact setup, sheet issuance, public read, external answer history, rate limiting, CSV gaps, and MCP reads; verify cleanup uses only throwaway data and services.
- [x] 5.3 Run the documented customer-loop integration checks and `openspec validate customer-loop --strict`; verify a clean database, OIDC-protected routes, public sheet access, and exact MCP inventory.
- [x] 5.4 Review the full change against `workflow-gates` and `decision-propagation`; verify gate verdicts and typed propagation results retain their existing answer contracts.
