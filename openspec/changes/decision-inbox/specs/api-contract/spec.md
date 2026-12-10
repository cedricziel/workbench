# Spec Delta

## ADDED Requirements

### Requirement: Decision operations use the shared registry

The shared operation registry SHALL include the decision inbox, history, single-answer, and bulk-answer operations. Each entry SHALL define its schemas, status codes, and HTTP and MCP surfaces as applicable.

#### Scenario: Registry drives decision routes and tools

- **WHEN** a client reads `/openapi.json` or calls MCP `tools/list`
- **THEN** each decision HTTP operation appears in OpenAPI
- **AND** only the two registered decision read tools appear in MCP

### Requirement: Decision operation routes

The decision operations SHALL use the following routes and registry ids:

- `get_decision_inbox` — `GET /api/orgs/{org_id}/decision-inbox`;
- `get_decision_history` — `GET /api/orgs/{org_id}/decisions/{decision_id}/history`;
- `answer_decision` — `POST /api/orgs/{org_id}/decisions/{decision_id}/answer`;
- `answer_decisions` — `POST /api/orgs/{org_id}/decision-answers`.

The first two operations SHALL have matching MCP tool names. The answer operations SHALL be HTTP-only.

#### Scenario: Document decision routes

- **WHEN** a client reads `/openapi.json`
- **THEN** all four decision routes and their request and response schemas are present

### Requirement: Decision operations enforce org membership

Every decision operation SHALL resolve the authenticated actor's org membership. An unknown or foreign-org decision SHALL return `404` without exposing decision data.

#### Scenario: Reject a foreign org decision

- **WHEN** an actor reads or answers a decision in an org they do not belong to
- **THEN** the operation returns `404` with no decision data or mutation

#### Scenario: Answer operations are not MCP tools

- **WHEN** an MCP client lists tools
- **THEN** `answer_decision` and `answer_decisions` are absent
