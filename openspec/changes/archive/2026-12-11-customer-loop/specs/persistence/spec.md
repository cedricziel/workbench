# Spec Delta

## ADDED Requirements

### Requirement: Persist project customer contacts

The store SHALL persist customer contacts under one project with an optional display label and a validated preferred language tag. A contact id SHALL be unique within its project.

#### Scenario: Keep contacts project-scoped
- **WHEN** a caller reads a contact through another project
- **THEN** the store returns not found and exposes no contact data

### Requirement: Persist immutable customer sheet snapshots

The store SHALL persist each sheet's project, contact, language, creation and expiry times, captured decision content, and optional intake profile reference. The sheet's decision set and captured content SHALL remain unchanged after creation.

#### Scenario: Preserve the captured questions
- **WHEN** a decision changes after a sheet is created
- **THEN** reading the sheet returns the captured question and option text

### Requirement: Persist revocable signed-link state

The store SHALL persist only a cryptographic digest of each signed link credential, its sheet id, expiry, revocation state, and rate-limit counters. The raw credential SHALL be returned only when the link is issued.

#### Scenario: Do not return a stored link credential
- **WHEN** an org member later reads sheet or link metadata
- **THEN** the response contains no raw link credential

#### Scenario: Revoke a link
- **WHEN** an org member revokes a sheet link
- **THEN** the store rejects that link on the next public request

### Requirement: Persist intake results without uploaded files

The store SHALL persist the intake profile, submission timestamp, content digest, CSV header, row count, and produced data-gap decision ids. It SHALL NOT persist the uploaded CSV bytes or cell contents.

#### Scenario: Read a completed intake
- **WHEN** an org member reads intake status
- **THEN** the result includes its digest, header, row count, and produced decision ids without file contents

### Requirement: Use the fresh schema path

Customer-loop persistence SHALL use the repository's fresh-database schema path and one schema version update. The implementation SHALL NOT add a legacy audience alias, dual read, or data migration.

#### Scenario: Initialize a fresh database
- **WHEN** the current schema initializes an empty database
- **THEN** all customer-loop tables and constraints are created by the current schema batch
