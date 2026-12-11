# Spec Delta

## ADDED Requirements

### Requirement: Manage secrets through HTTP without returning values
The shared API contract SHALL define `PUT` and `DELETE /api/orgs/{org_id}/secrets/{name}`, `GET /api/orgs/{org_id}/secrets`, and the corresponding project routes under `/api/projects/{id}/secrets`. Writes SHALL accept `{ "value": "..." }`. Responses SHALL return names and non-sensitive timestamps only, and SHALL NOT have MCP tool names.

#### Scenario: Document HTTP secret operations
- **WHEN** a client reads the OpenAPI document
- **THEN** it lists secret write, metadata-list, and delete routes with request and response schemas
- **AND** no schema includes a secret value in a response

#### Scenario: Keep secret writes out of MCP
- **WHEN** an MCP client lists tools
- **THEN** no secret write, metadata-list, or delete operation appears
