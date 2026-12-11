# Spec Delta

## ADDED Requirements

### Requirement: Custom-domain HTTP operations

The shared operation registry SHALL include HTTP-only operations to list, attach, verify, replace a challenge for, detach, and read the audit history of project domains. Each operation SHALL declare request and response schemas, status codes, and project membership behavior.

#### Scenario: Document custom-domain operations
- **WHEN** a client reads `/openapi.json`
- **THEN** it lists `GET /api/projects/{id}/domains`, `POST /api/projects/{id}/domains`, `POST /api/projects/{id}/domains/{domain_id}/verify`, `POST /api/projects/{id}/domains/{domain_id}/challenge`, `DELETE /api/projects/{id}/domains/{domain_id}`, and `GET /api/projects/{id}/domains/{domain_id}/history`
- **AND** these operations do not appear in the MCP tool inventory

#### Scenario: Reject access to a foreign project
- **WHEN** a member requests or changes domains for a project outside their org
- **THEN** the operation returns `404`
- **AND** it exposes no domain, verification, certificate, or audit data

#### Scenario: Return verification instructions once
- **WHEN** a member attaches a domain or replaces an expired challenge
- **THEN** the response contains the TXT record name and current token needed to prove ownership
- **AND** later list, status, and history responses do not contain the token

#### Scenario: Read domain audit history
- **WHEN** an org member requests history for an attached domain
- **THEN** the response lists lifecycle events in creation order with actor or system attribution
- **AND** it contains no challenge tokens or private certificate material
