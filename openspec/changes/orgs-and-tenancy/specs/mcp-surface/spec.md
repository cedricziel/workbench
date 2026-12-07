# Spec Delta

## MODIFIED Requirements

### Requirement: Project-first tool inventory

The MCP `tools/list` response SHALL expose exactly these tools:
`get_health`, `create_org`, `list_orgs`, `get_org`, `update_org`, `delete_org`,
`list_members`, `update_member`, `remove_member`, `create_project`,
`list_projects`, `get_project`, `update_project`, `delete_project`,
`submit_attempt`, `list_attempts`, `get_attempt`, `list_deliveries`,
`get_delivery`, `list_agents`, `create_agent`, `get_agent`, `update_agent`,
`delete_agent`, `list_skills`, `create_skill`, `get_skill`, `update_skill`,
`delete_skill`, `list_triggers`, `create_trigger`, `get_trigger`,
`update_trigger`, `delete_trigger`, `list_runs`, `get_run`, `wait_for_attempt`,
`get_overview`, `get_board`, `create_stage`, `update_stage`, `delete_stage`,
`create_work_item`, `get_work_item`, `update_work_item`, `move_work_item`,
`delete_work_item`, and `start_work_item`.
No job-shaped or legacy tool names SHALL be advertised. The inventory SHALL be
generated from the shared operation registry, with `wait_for_attempt` as the
only tool that has no HTTP counterpart. The same inventory SHALL be returned
over every transport, in a deterministic order that does not change while the
registry is unchanged.

Invite and token operations SHALL NOT be tools.

#### Scenario: Tool list is project-first

- **WHEN** an MCP client calls `tools/list`
- **THEN** the returned tool names are `get_health`, `create_org`, `list_orgs`,
  `get_org`, `update_org`, `delete_org`, `list_members`, `update_member`,
  `remove_member`, `create_project`, `list_projects`, `get_project`,
  `update_project`, `delete_project`, `submit_attempt`, `list_attempts`,
  `get_attempt`, `list_deliveries`, `get_delivery`, `list_agents`,
  `create_agent`, `get_agent`, `update_agent`, `delete_agent`, `list_skills`,
  `create_skill`, `get_skill`, `update_skill`, `delete_skill`, `list_triggers`,
  `create_trigger`, `get_trigger`, `update_trigger`, `delete_trigger`,
  `list_runs`, `get_run`, `wait_for_attempt`, `get_overview`, `get_board`,
  `create_stage`, `update_stage`, `delete_stage`, `create_work_item`,
  `get_work_item`, `update_work_item`, `move_work_item`, `delete_work_item`,
  and `start_work_item`
- **AND** the order is stable across calls

#### Scenario: Removed tools are not callable

- **WHEN** an MCP client calls a tool name outside that set
- **THEN** the response is a JSON-RPC error with code `-32602`

#### Scenario: Inventory matches across transports

- **WHEN** a client lists tools once over stdio and once over HTTP
- **THEN** both responses contain the same tool names, descriptions, titles,
  input schemas, output schemas, and annotations

#### Scenario: Invite and token tools do not exist

- **WHEN** an MCP client calls `create_invite`, `accept_invite` or
  `create_token`
- **THEN** the response is a JSON-RPC error with code `-32602`

### Requirement: create_project tool

`create_project` SHALL accept a required `org_id` and an optional `name`. The
caller SHALL be a member of that org; a non-member SHALL produce a tool error.
It SHALL create a project with the same identity, slug, repository, and
deployment URL rules as the HTTP creation endpoint and SHALL return the project
JSON as text content.

#### Scenario: Create a project over MCP

- **WHEN** an MCP client calls `create_project` with
  `{"org_id":"<acme-id>","name":"Coffee Shop"}`
- **THEN** the result is not an error
- **AND** its text content is a project JSON object with slug `coffee-shop`, the
  org id, a UUID id, a repository URL, and the `/apps/acme/coffee-shop/` URL

#### Scenario: Invalid project arguments are tool errors

- **WHEN** an MCP client calls `create_project` without `org_id` or with a
  non-string `name`
- **THEN** the result has `isError` true and an error message

#### Scenario: A non-member cannot create

- **WHEN** an MCP client calls `create_project` for an org it does not belong to
- **THEN** the result has `isError` true

### Requirement: Project reading tools

`list_projects` SHALL accept a required `org_id` and SHALL return that org's
projects newest first. `get_project` SHALL accept exactly one of a project `id`
UUID or a pair of `org_id` and project `slug`, and SHALL return that project.
Supplying both forms, neither, an unknown slug, or an org the caller does not
belong to SHALL produce a tool error.

#### Scenario: List projects over MCP

- **WHEN** an MCP client calls `list_projects` with an org it belongs to
- **THEN** the result is not an error
- **AND** its text content is a JSON array of that org's projects with the
  newest first

#### Scenario: Get an unknown project

- **WHEN** an MCP client calls `get_project` with an id that does not exist
- **THEN** the result has `isError` true and a message naming the missing project

#### Scenario: Resolve a project by slug

- **WHEN** an MCP client calls `get_project` with
  `{"org_id":"<acme-id>","slug":"coffee-shop"}` for an existing project
- **THEN** the result is not an error and contains that project's UUID

#### Scenario: Reject ambiguous project lookup

- **WHEN** an MCP client calls `get_project` with both `id` and `slug`
- **THEN** the result has `isError` true and no project is returned

#### Scenario: A foreign org is a tool error

- **WHEN** an MCP client calls `list_projects` for an org it does not belong to
- **THEN** the result has `isError` true
- **AND** no project data is returned

## ADDED Requirements

### Requirement: Org tools

`create_org` SHALL accept an optional `name`, create the org, make the caller
its owner, and return the org JSON. `list_orgs` SHALL return the caller's orgs
newest first. `get_org` SHALL return one org the caller belongs to.

`update_org` SHALL accept `org_id` and a required `name` and SHALL require the
`admin` or `owner` role. `delete_org` SHALL accept `org_id`, require `owner`,
and refuse while the org holds a live project.

`list_members` SHALL return the org's memberships and SHALL require the `admin`
or `owner` role. `update_member` SHALL accept `org_id`, `subject` and `role` and
SHALL require `owner`. `remove_member` SHALL accept `org_id` and `subject`,
require `admin`, and refuse to remove an `owner` unless the caller is an
`owner`.

#### Scenario: Create an org over MCP

- **WHEN** an authenticated MCP client calls `create_org` with
  `{"name":"Acme"}`
- **THEN** the result is not an error and contains the org with slug `acme`
- **AND** the caller's membership is `owner`

#### Scenario: A non-member cannot read an org

- **WHEN** an MCP client calls `get_org` for an org it does not belong to
- **THEN** the result has `isError` true

#### Scenario: Only an owner changes a role

- **WHEN** an admin calls `update_member` to promote a member to `admin`
- **THEN** the result has `isError` true
- **AND** the role is unchanged
