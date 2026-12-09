# Spec Delta

## MODIFIED Requirements

### Requirement: create_project tool

`create_project` SHALL accept a required `org_id`, an optional `name`, and an
optional `repository_url`. The caller SHALL be a member of that org; a
non-member SHALL produce a tool error. It SHALL create a project with the same
identity, slug, repository, and deployment URL rules as the HTTP project
creation endpoint. It SHALL return the project JSON as text content, with
`repository_url` as the client-visible repository reference and never the
internal forge address.

#### Scenario: Create a project over MCP

- **WHEN** an MCP client calls `create_project` with
  `{"org_id":"<acme-id>","name":"Coffee Shop"}`
- **THEN** the result is not an error
- **AND** its text content is a project JSON object with slug `coffee-shop`, the
  org id, a UUID id, a client-visible repository URL, and the
  `/apps/acme/coffee-shop/` URL

#### Scenario: Invalid project arguments are tool errors

- **WHEN** an MCP client calls `create_project` without `org_id` or with a
  non-string `name`
- **THEN** the result has `isError` true and an error message

#### Scenario: A non-member cannot create

- **WHEN** an MCP client calls `create_project` for an org it does not belong to
- **THEN** the result has `isError` true
