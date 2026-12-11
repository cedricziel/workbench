# orgs-and-tenancy Specification

## Purpose

TBD - created by archiving change orgs-and-tenancy. Update Purpose after archive.

## Requirements

### Requirement: Org creation

Any authenticated caller SHALL be able to create an org with
`POST /api/orgs`, accepting an optional `name`. A successful request SHALL
return `201` with the org and SHALL make the caller its `owner` in the same
operation.

The org SHALL have a server-generated UUID, a globally unique slug, a name, a
creator subject, and creation and update timestamps.

#### Scenario: Create an org

- **WHEN** a signed-in person posts `{"name":"Acme"}` to `/api/orgs`
- **THEN** the response is `201` with an org whose slug is `acme`
- **AND** the caller is listed as its owner
- **AND** `GET /api/orgs` for that caller contains the org

#### Scenario: Create an org without a name

- **WHEN** a signed-in person posts `{}` to `/api/orgs`
- **THEN** the response is `201` with an org named `org`
- **AND** the slug is `org`, or a numeric suffix when taken

#### Scenario: Anonymous creation is rejected

- **WHEN** a request without a session or token posts to `/api/orgs`
- **THEN** the response is `401`

### Requirement: Org slug and name validation

Org slugs SHALL be lowercase ASCII, hyphen-separated, at most 48 characters
including a numeric suffix, and unique across all orgs. Collisions SHALL append
the smallest available suffix, truncating the base as needed. A slug SHALL NOT
change after creation.

An org name SHALL be non-empty, at most 80 characters, and default to `org`
when absent. Invalid JSON or a non-string name SHALL return `400`.

#### Scenario: Duplicate names get distinct slugs

- **WHEN** two orgs are created with the name `Acme`
- **THEN** the first slug is `acme`
- **AND** the second slug is `acme-2`

#### Scenario: Rename does not change the slug

- **WHEN** an owner renames an org
- **THEN** the name changes
- **AND** the slug is unchanged

### Requirement: Org reading and listing

`GET /api/orgs` SHALL return the orgs the caller is a member of, newest first.
`GET /api/orgs/:org_id` SHALL return one org when the caller is a member.

A request naming an org the caller is not a member of SHALL return `404`. An
invalid org id SHALL return `400`.

#### Scenario: Listing is scoped to memberships

- **WHEN** a caller belongs to one of two orgs and calls `GET /api/orgs`
- **THEN** only that org is returned

#### Scenario: A stranger sees not found

- **WHEN** a caller requests an org they do not belong to
- **THEN** the response is `404`

### Requirement: Org rename and delete

`PATCH /api/orgs/:org_id` SHALL accept a required non-empty `name` and SHALL
require the `admin` or `owner` role. `DELETE /api/orgs/:org_id` SHALL require
the `owner` role, SHALL soft-delete the org, and SHALL return `409` while the
org holds a live project.

A member without the required role on an org that exists SHALL receive `403`.

#### Scenario: Admin renames an org

- **WHEN** an admin patches `{"name":"Acme Labs"}`
- **THEN** the response is `200` with the new name
- **AND** the slug is unchanged

#### Scenario: Member cannot rename

- **WHEN** a member patches the org name
- **THEN** the response is `403`

#### Scenario: Deleting an org with projects

- **WHEN** an owner deletes an org that still has a live project
- **THEN** the response is `409`
- **AND** the org remains live

#### Scenario: Deleting an empty org

- **WHEN** an owner deletes an org with no live project
- **THEN** the response is `200` and `deleted_at` is set
- **AND** the org no longer appears in `GET /api/orgs`

### Requirement: Membership and roles

A membership SHALL bind one subject to one org with a role of `owner`, `admin`
or `member`. The pair of org and subject SHALL be unique. Every org SHALL have
at least one owner at all times.

`GET /api/orgs/:org_id/members` SHALL require `admin` or `owner`.

#### Scenario: The creator is the first owner

- **WHEN** an org is created
- **THEN** its member list contains exactly the creator with role `owner`

#### Scenario: Membership is unique per subject

- **WHEN** a caller who is already a member accepts an invite
- **THEN** the response is `409`
- **AND** no second membership is created

### Requirement: Role changes and removal

Only an `owner` SHALL change a role, with `PATCH
/api/orgs/:org_id/members/:subject` accepting `owner`, `admin` or `member`. An
`admin` MAY remove a `member` with `DELETE
/api/orgs/:org_id/members/:subject`; removing an `admin` or `owner` SHALL
require `owner`.

Demoting or removing the last owner SHALL return `409`. A caller MAY remove
themselves when another owner remains.

#### Scenario: Owner promotes a member

- **WHEN** an owner patches a member to `admin`
- **THEN** the response is `200` with role `admin`

#### Scenario: Last owner cannot be removed

- **WHEN** an owner deletes their own membership as the only owner
- **THEN** the response is `409`
- **AND** the membership remains

#### Scenario: Admin cannot remove an owner

- **WHEN** an admin deletes an owner's membership
- **THEN** the response is `403`
- **AND** the owner remains

### Requirement: Member capabilities

A `member` SHALL read the org, create projects in it, and act on every project
in it. A `member` SHALL NOT invite, rename the org, change roles, or delete the
org.

#### Scenario: Member creates a project

- **WHEN** a member posts a project to the org
- **THEN** the project is created under that org

#### Scenario: Member cannot invite

- **WHEN** a member posts an invite
- **THEN** the response is `403`

### Requirement: Invites

`POST /api/orgs/:org_id/invites` SHALL require `admin` or `owner` and accept a
role of `member` or `admin`, defaulting to `member`. It SHALL return `201` with
the invite metadata and the raw token exactly once. The server SHALL store only
a hash of the token.

An invite SHALL expire 168 hours after creation. `GET
/api/orgs/:org_id/invites` SHALL list the org's invites without token values.
`DELETE /api/orgs/:org_id/invites/:invite_id` SHALL revoke an unredeemed
invite.

#### Scenario: Admin creates an invite

- **WHEN** an admin posts `{"role":"member"}`
- **THEN** the response is `201` with a token and its expiry
- **AND** a later list shows the invite without the token

#### Scenario: Literal tokens are not stored

- **WHEN** the invite is read back
- **THEN** no response contains the raw token

#### Scenario: Revoked invite stops working

- **WHEN** an admin revokes an invite and a caller redeems its token
- **THEN** the response is `404`

### Requirement: Invite redemption

`POST /api/invites/:token/accept` SHALL require authentication and SHALL add the
caller as a member with the invited role in the same operation.

An unknown or revoked token SHALL return `404`, an expired or already redeemed
token SHALL return `410`, and an existing membership SHALL return `409` without
altering the role. Redemption SHALL mark the invite redeemed with the caller's
subject.

#### Scenario: Redeem an invite

- **WHEN** a signed-in person accepts a valid invite
- **THEN** the response is `201` with their membership
- **AND** the invite is marked redeemed
- **AND** a second acceptance returns `410`

#### Scenario: Expired invite

- **WHEN** an invite older than 168 hours is accepted
- **THEN** the response is `410`
- **AND** no membership is created

### Requirement: Actor resolution

Every protected HTTP request and every MCP call SHALL resolve an actor carrying
the caller's subject, username and org memberships. The actor SHALL be derived
from the session cookie or the bearer token, never from a request body.

The MCP toolset SHALL receive the actor from the transport. Stdio SHALL resolve
the subject from `WORKBENCH_STDIO_SUBJECT` and its stored memberships.

#### Scenario: Session and token resolve the same actor

- **WHEN** the same person calls `GET /api/orgs` once with a session and once
  with a bearer token they created
- **THEN** both responses list the same orgs

#### Scenario: Stdio without a membership

- **WHEN** stdio runs with a subject that has no membership and calls an
  org-scoped tool
- **THEN** the tool result has `isError` true
- **AND** no org data is returned

### Requirement: Org isolation

A request for a project, attempt, board or member that belongs to an org the
caller is not a member of SHALL return `404`. Membership SHALL be checked from
the stored project owner, not from a caller-supplied org id.

#### Scenario: Foreign project reads as missing

- **WHEN** a member of org A requests a project that belongs to org B
- **THEN** the response is `404`
- **AND** no project data is returned

#### Scenario: Foreign project cannot be changed

- **WHEN** a member of org A submits an attempt to a project in org B
- **THEN** the response is `404`
- **AND** no attempt is created

### Requirement: Org workflow policy is org-scoped

The system SHALL provide org-scoped workflow policy reads and updates for all four gates. Only an org owner or admin SHALL update org policy. A caller outside the org SHALL receive `404` without policy data.

#### Scenario: Org admin updates policy
- **WHEN** an org admin enables and locks the spec gate
- **THEN** the org policy reports the enabled and locked values

#### Scenario: Org member cannot update policy
- **WHEN** an ordinary member tries to update org workflow policy
- **THEN** the request returns `403`
- **AND** the policy remains unchanged

#### Scenario: Foreign org policy is hidden
- **WHEN** a caller outside the org reads or updates its workflow policy
- **THEN** the request returns `404`
- **AND** no policy values are returned

### Requirement: Project gate overrides follow org policy locks

An org member SHALL read and update gate overrides for a project in that org. A locked org gate SHALL reject a project override update with `409` and SHALL retain the existing override. Project reads SHALL include the stored override, org lock, and effective value for every gate.

#### Scenario: Member updates a project override
- **WHEN** an org member enables the preview gate for a project and the org has not locked it
- **THEN** the project override is stored and the effective setting is enabled

#### Scenario: Locked gate override is refused
- **WHEN** an org member changes an override for an org-locked gate
- **THEN** the request returns `409`
- **AND** the stored override remains unchanged

#### Scenario: Foreign project override is hidden
- **WHEN** a caller outside the owning org reads or updates a project's gate overrides
- **THEN** the request returns `404`
- **AND** no override values are returned
