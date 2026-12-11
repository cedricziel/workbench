# customer-loop Specification

## Purpose

Lets a project collect decisions and structured data from a customer without creating an org account. Customer access stays limited to an expiring sheet link, and deterministic intake reports missing fields without importing or executing customer data.

## Requirements

### Requirement: Store customer contact language per project

Each project SHALL support customer contacts with a preferred BCP 47 language tag. A contact SHALL belong to exactly one project, and a sheet SHALL use the contact language captured when the sheet is created.

#### Scenario: Set a contact language
- **WHEN** an org member creates or updates a project customer contact with a valid language tag
- **THEN** the contact stores that language and later sheets use it unless the member selects another contact

#### Scenario: Reject an invalid language tag
- **WHEN** an org member submits an empty, malformed, or oversized language tag
- **THEN** the request fails without changing the contact

### Requirement: Create customer sheets from a decision snapshot

An org member SHALL create a customer sheet for one contact and one project from open decisions with audience `customer`. The sheet SHALL retain the selected decision ids and their displayed text as an immutable snapshot. A sheet SHALL contain at most 50 decisions.

#### Scenario: Create a sheet
- **WHEN** an org member creates a sheet with eligible customer decisions
- **THEN** the response identifies the project, contact, language, decision ids, and sheet expiry
- **AND** later decisions do not appear in that sheet

#### Scenario: Reject a non-customer decision
- **WHEN** a sheet request includes a decision outside its project, an answered decision, or a decision whose audience is not `customer`
- **THEN** the request fails without creating a sheet or link

#### Scenario: Reject an oversized sheet
- **WHEN** a sheet request contains more than 50 distinct decisions
- **THEN** the request fails without creating a sheet or link

### Requirement: Render customer sheets as translated plain text

The system SHALL render each sheet in its captured language through a translation port. When no translation adapter is configured, the system SHALL return the source text unchanged and SHALL identify the result language as the source language. Customer-provided text SHALL be rendered as text and SHALL NOT be interpreted as HTML.

#### Scenario: Render with the default translator
- **WHEN** a customer opens a sheet while no model-backed translator is configured
- **THEN** the sheet shows the original questions, options, and defaults without failing

#### Scenario: Render customer text safely
- **WHEN** a sheet includes text containing HTML markup
- **THEN** the browser displays that text literally and executes no markup or script

### Requirement: Issue an expiring link scoped to one sheet

Each customer sheet SHALL have one signed bearer link that is valid for seven days, scoped to that sheet, and revocable by an org member. The link SHALL grant no org, project, inbox, MCP, or other sheet access. The service SHALL rate-limit public requests to 60 per sheet link in a rolling hour.

#### Scenario: Open a valid sheet link
- **WHEN** a caller presents a valid unexpired link
- **THEN** the service returns only the sheet snapshot and its answer state

#### Scenario: Reject an expired or revoked link
- **WHEN** a caller presents an expired, revoked, malformed, or unknown link
- **THEN** the service returns `404` without returning sheet or project details

#### Scenario: Keep one sheet link scoped
- **WHEN** a caller uses a valid link to request another sheet, decision, project, or org resource
- **THEN** the request returns `404` and exposes no other resource data

#### Scenario: Rate-limit public access
- **WHEN** a link exceeds 60 public requests in a rolling hour
- **THEN** further requests return `429` until the window allows another request

### Requirement: Record customer answers through the decision answer path

A caller with a valid sheet link SHALL answer an open decision included in that sheet with one listed option or plain text of at most 4,000 UTF-8 bytes. The answer SHALL use the existing Factory answer operation and append-only answer event. The event actor SHALL identify the external customer contact and sheet without claiming a verified person identity. The public route SHALL accept no propagation action or produced-reference fields.

#### Scenario: Answer a listed option
- **WHEN** a caller submits a listed option for an open decision on the sheet
- **THEN** the existing answer path records the answer, time, and external sheet actor
- **AND** the sheet shows the decision as answered

#### Scenario: Reject an answer outside the sheet
- **WHEN** a caller submits an answer for a decision not captured by that sheet
- **THEN** the service returns `404` and the decision remains unchanged

#### Scenario: Reject oversized or markup answers
- **WHEN** a caller submits an answer over 4,000 bytes or containing HTML markup
- **THEN** the request fails without answering the decision

#### Scenario: Reject a repeated answer
- **WHEN** a caller submits another answer for a decision already answered
- **THEN** the service returns a conflict and preserves the first answer event

### Requirement: Inspect bounded customer CSV intake

An org member SHALL define a project intake profile with required field names. A customer SHALL submit a UTF-8 CSV file of at most 2 MiB through a valid sheet link that includes that profile. The system SHALL inspect only the header and row count, discard the file contents after inspection, and file one deduplicated `data-gap` decision for each required field absent from the header.

#### Scenario: File gaps from a CSV header
- **WHEN** a customer submits a valid CSV whose header omits required fields
- **THEN** the system records the header and row count without retaining file contents
- **AND** it files one customer-audience `data-gap` decision for each missing field

#### Scenario: Accept a complete header
- **WHEN** a customer submits a valid CSV containing every required field
- **THEN** the system records a completed intake with no data-gap decisions

#### Scenario: Reject an invalid or oversized upload
- **WHEN** a customer submits a non-UTF-8, malformed, empty, or larger-than-2-MiB file
- **THEN** the service rejects the upload without storing file contents or filing decisions

#### Scenario: Reject an upload without an intake profile
- **WHEN** a customer submits a file through a sheet without an intake profile
- **THEN** the service returns `404` and stores no intake result

### Requirement: Treat customer input as untrusted

The system SHALL accept customer answers only as plain text and uploaded data only as bounded CSV. It SHALL not execute, render, or pass customer input to a model in this change. Public inputs and signed link values SHALL not appear in application logs, traces, or error bodies.

#### Scenario: Customer content cannot execute
- **WHEN** customer text or CSV cells contain code, markup, or prompt instructions
- **THEN** the system stores no executable content and invokes no agent or model

#### Scenario: Keep public link values out of telemetry
- **WHEN** a request uses a customer sheet link
- **THEN** logs, traces, and error responses omit the link value
