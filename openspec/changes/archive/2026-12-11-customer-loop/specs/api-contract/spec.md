# Spec Delta

## ADDED Requirements

### Requirement: Manage customer contacts, sheets, and intake profiles over HTTP

The authenticated API SHALL expose project-scoped management routes for contacts, sheets, link replacement and revocation, intake profiles, and intake results. Each route SHALL call Factory and SHALL return `404` for an unknown or foreign project.

#### Scenario: Use the customer management routes
- **WHEN** an org member uses the customer management API
- **THEN** the API exposes `GET` and `POST /api/projects/:id/customer-contacts`, `PATCH /api/projects/:id/customer-contacts/:contact_id`, `POST /api/projects/:id/customer-sheets`, `GET /api/projects/:id/customer-sheets/:sheet_id`, `POST /api/projects/:id/customer-sheets/:sheet_id/link`, `POST /api/projects/:id/customer-sheets/:sheet_id/revoke`, `GET` and `PUT /api/projects/:id/customer-intake/profile`, and `GET /api/projects/:id/customer-intakes/:intake_id`

#### Scenario: Create a customer sheet
- **WHEN** an org member posts selected customer decision ids and a contact id to `POST /api/projects/:id/customer-sheets`
- **THEN** the response returns sheet metadata and the raw signed link exactly once

#### Scenario: Read sheet metadata
- **WHEN** an org member calls `GET /api/projects/:id/customer-sheets/:sheet_id`
- **THEN** the response returns expiry, language, decision ids, and answer state without the raw link

#### Scenario: Revoke a sheet link
- **WHEN** an org member posts to `POST /api/projects/:id/customer-sheets/:sheet_id/revoke`
- **THEN** the response confirms revocation and the link no longer grants public access

#### Scenario: Replace a lost sheet link
- **WHEN** an org member posts to `POST /api/projects/:id/customer-sheets/:sheet_id/link`
- **THEN** the response returns one new signed link and revokes the previous link

### Requirement: Expose narrowly scoped public sheet routes

The API SHALL expose `GET /customer/sheets/:token`, `POST /customer/sheets/:token/decisions/:decision_id/answer`, and `POST /customer/sheets/:token/intake`. These routes SHALL accept the signed link as their only authorization and SHALL not expose other project, org, decision, or sheet operations. The intake route SHALL accept `text/csv` bodies only.

#### Scenario: Read a public sheet
- **WHEN** a caller opens a valid token at `GET /customer/sheets/:token`
- **THEN** the response renders the captured sheet as escaped HTML with `Referrer-Policy: no-referrer`

#### Scenario: Submit an answer
- **WHEN** a caller submits a listed option or plain-text form answer to the answer route
- **THEN** the response renders the updated sheet without exposing org or membership data

#### Scenario: Submit intake data
- **WHEN** a caller submits a CSV file to the intake route for a sheet with an intake profile
- **THEN** the response renders the intake result and created data-gap questions

#### Scenario: Reject invalid public input
- **WHEN** a public request has an invalid body, token, or route resource
- **THEN** the response returns `400` for malformed input or `404` for inaccessible resources without writing an answer or intake result

#### Scenario: Report a public rate limit
- **WHEN** a valid link exceeds its request limit
- **THEN** the response is `429` with a retry interval and no customer content

### Requirement: Keep customer-link answers out of the MCP write surface

MCP SHALL NOT expose a customer answer or upload operation. A customer link SHALL NOT authorize MCP calls.

#### Scenario: Reject customer writes through MCP
- **WHEN** a caller presents a customer sheet token to MCP or invokes a customer answer or upload tool
- **THEN** MCP returns an authorization or unknown-tool error and writes nothing
