# Spec Delta

## ADDED Requirements

### Requirement: Durable custom-domain claims and certificates

The factory store SHALL persist each domain's project and org scope, normalized hostname, verification and TLS state, challenge hash and expiry, certificate metadata, encrypted certificate private key, and lifecycle timestamps. A fresh schema SHALL provide this storage without importing or migrating domain records from an earlier layout.

#### Scenario: Domain state survives restart
- **WHEN** a domain is verified, issued a certificate, and the server restarts
- **THEN** its hostname, verification state, certificate expiry, and route eligibility are unchanged

#### Scenario: Private key is encrypted in storage
- **WHEN** an ACME private key is persisted
- **THEN** only encrypted key material is stored
- **AND** the factory can decrypt it with the configured encryption key for ingress use

### Requirement: Enforce global hostname uniqueness atomically

Domain claim creation SHALL atomically reserve a normalized hostname across all projects and orgs. Pending and ownership-lost claims SHALL remain unique until detach removes the ingress route and releases the claim.

#### Scenario: Concurrent projects claim one hostname
- **WHEN** two projects concurrently attach the same normalized hostname
- **THEN** exactly one claim succeeds
- **AND** the other receives a conflict without learning the winning project's identity

#### Scenario: Detach releases the hostname after route removal
- **WHEN** a domain is detached
- **THEN** the route removal and claim release are completed in that order
- **AND** no route for the released hostname remains

### Requirement: Keep domain audit history append-only

The factory store SHALL retain an append-only event for every domain lifecycle action. Events SHALL preserve project and org scope, actor or system attribution, event type, and creation time without storing challenge tokens or private key material.

#### Scenario: Domain history survives restart
- **WHEN** a member attaches, verifies, and detaches a domain and the server restarts
- **THEN** each event remains available in its original order with the same attribution

#### Scenario: Audit events omit secrets
- **WHEN** an audit event records challenge or certificate activity
- **THEN** it contains no TXT token or plaintext private key
