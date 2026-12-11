# Spec Delta

## Purpose

Allows org members to route a project's production deployment on a domain they control, with verified ownership, managed TLS, and auditable lifecycle state.

## ADDED Requirements

### Requirement: Attach a unique production hostname

An org member SHALL attach a normalized DNS hostname to a project in that org. A hostname SHALL be claimed by at most one project across the factory, including while ownership verification is pending or lost. Wildcards, IP literals, public suffixes, the factory origin, and the configured apps base domain SHALL be rejected. A project SHALL have at most five attached domains.

#### Scenario: Attach a hostname to a project
- **WHEN** an org member attaches an available valid hostname to a project
- **THEN** the factory creates a pending domain claim and returns its verification instructions
- **AND** the claim reserves the normalized hostname globally

#### Scenario: Another org already claimed the hostname
- **WHEN** a member of another org attaches a hostname already claimed by a project
- **THEN** the request returns a conflict without disclosing the owning org or project
- **AND** no second claim is created

#### Scenario: Project reaches its domain limit
- **WHEN** a member attaches a sixth domain to a project
- **THEN** the request returns a limit error
- **AND** no domain claim is created

### Requirement: Prove domain ownership with DNS

Each new domain claim SHALL receive a cryptographically random DNS TXT challenge at `_workbench-challenge.<hostname>`. A pending challenge SHALL expire after 24 hours, and verification SHALL succeed only when the exact current token is returned by DNS. On success, the token becomes the ongoing ownership proof used for scheduled rechecks. A member MAY request a replacement challenge after pending expiry.

#### Scenario: Verify a current challenge
- **WHEN** a member requests verification and DNS returns the exact current TXT token
- **THEN** the domain becomes verified
- **AND** the challenge is no longer usable

#### Scenario: DNS does not contain the current token
- **WHEN** a member requests verification and DNS returns no matching TXT value
- **THEN** the domain remains unverified
- **AND** no app route is created

#### Scenario: An expired challenge is checked
- **WHEN** DNS contains a token whose challenge has expired
- **THEN** verification fails and the domain remains unverified

### Requirement: Reverify ownership and prevent dangling routes

The system SHALL recheck every verified domain at least once every 24 hours. If the current TXT proof is absent or mismatched, the system SHALL remove the app route immediately, mark ownership as lost, and keep the hostname reserved to its existing claim until the member detaches it.

#### Scenario: Ownership proof disappears
- **WHEN** a scheduled check no longer finds the current TXT proof
- **THEN** the domain route is removed before the next request can reach the app
- **AND** the domain is marked as requiring verification
- **AND** another org cannot claim the hostname

#### Scenario: DNS recheck cannot complete
- **WHEN** the DNS resolver cannot complete a scheduled ownership check because of a timeout or resolver error
- **THEN** the existing route stays in place and the check is retried with backoff
- **AND** the failed check is visible in domain status

#### Scenario: DNS recheck keeps failing past the grace period
- **WHEN** no ownership check has completed successfully for one hour after the first failed check
- **THEN** the route is removed and the domain is marked as requiring verification

#### Scenario: Ownership is restored
- **WHEN** a member requests verification after restoring the current TXT proof
- **THEN** ownership returns to verified
- **AND** routing may resume only after the domain has a valid certificate

### Requirement: Issue certificates before routing production traffic

After ownership is verified, the system SHALL issue a certificate using ACME HTTP-01. It SHALL create an application route only after certificate issuance succeeds and ownership remains verified. ACME account and directory settings SHALL come from server configuration.

#### Scenario: Certificate issuance succeeds
- **WHEN** a verified domain receives a valid ACME certificate
- **THEN** the certificate is installed at ingress
- **AND** the production route becomes active for that project's current deployment

#### Scenario: Certificate issuance fails
- **WHEN** ACME cannot issue a certificate for a verified domain
- **THEN** the domain reports a TLS failure state and an actionable error
- **AND** no app route is created

#### Scenario: ACME applies a rate limit
- **WHEN** ACME rejects an order with a rate-limit response
- **THEN** the domain reports a rate-limited TLS state and retry time
- **AND** the system does not retry before the indicated time

#### Scenario: ACME challenge is in progress
- **WHEN** ACME performs HTTP-01 validation for a verified domain
- **THEN** ingress serves only the challenge response for that hostname
- **AND** it does not route application requests to the project

### Requirement: Renew certificates and surface failures

The system SHALL renew certificates beginning 30 days before expiry. A failed renewal SHALL retain the existing route only while its certificate remains valid; when the certificate expires, the route SHALL be removed. Domain status SHALL expose renewal and failure state to org members.

#### Scenario: Renewal succeeds
- **WHEN** ACME renews a certificate before expiry
- **THEN** ingress replaces it with the renewed certificate
- **AND** the production route remains active

#### Scenario: Renewal fails while certificate is valid
- **WHEN** an ACME renewal attempt fails before the installed certificate expires
- **THEN** the existing route remains active until certificate expiry
- **AND** the domain reports the failed renewal and next retry state

#### Scenario: Certificate expires after failed renewal
- **WHEN** the installed certificate expires without a successful renewal
- **THEN** the production route is removed
- **AND** the domain reports a TLS failure state

### Requirement: Keep certificate private keys encrypted

The system SHALL encrypt certificate private keys at rest using an operator-configured encryption key. Private key material SHALL NOT appear in HTTP or MCP responses, application logs, or audit event payloads.

#### Scenario: Read a domain certificate status
- **WHEN** an org member reads domain details
- **THEN** the response includes certificate status and expiry but no private key material

#### Scenario: Inspect stored certificate material
- **WHEN** the database is inspected after certificate issuance
- **THEN** the private key is not present in plaintext

### Requirement: Guide apex and subdomain DNS setup

Domain instructions SHALL direct subdomains to use a CNAME to the project's configured apps hostname. Apex domains SHALL use A records to the configured ingress address or a DNS-provider ALIAS/ANAME where supported. The system SHALL NOT claim that an apex CNAME is portable or generally supported.

#### Scenario: Read subdomain instructions
- **WHEN** a member attaches `www.example.com`
- **THEN** the instructions include the TXT challenge and CNAME target for the project's apps hostname

#### Scenario: Read apex instructions
- **WHEN** a member attaches `example.com`
- **THEN** the instructions include the TXT challenge and the configured ingress A-record addresses
- **AND** they identify ALIAS/ANAME as provider-specific options

### Requirement: Keep previews on the apps domain

Custom domains SHALL route only a project's production deployment. Attempt preview deployments SHALL continue to use their attempt-scoped hostname on the configured apps domain and SHALL NOT use a project's custom domain.

#### Scenario: Stage a preview while a custom domain is active
- **WHEN** an attempt stages a preview for a project with an active custom domain
- **THEN** the preview uses its attempt-scoped apps-domain hostname
- **AND** the custom production route continues to target the active production deployment

### Requirement: Detach domains safely

An org member SHALL detach a domain from its project. Detach SHALL remove ingress routing before releasing the global hostname claim and deleting its certificate material. A detached hostname SHALL require a fresh ownership challenge before it can be attached again.

#### Scenario: Detach an active domain
- **WHEN** a member detaches a domain with an active route
- **THEN** ingress removes the route before the hostname claim is released
- **AND** stored certificate material is deleted

#### Scenario: Reattach a detached hostname
- **WHEN** a member attaches a previously detached hostname
- **THEN** a new challenge token is issued
- **AND** the prior verification is not reused

### Requirement: Record domain lifecycle audit events

The system SHALL append an audit event for claim creation, challenge replacement, verification success or loss, certificate issuance, renewal or failure, route activation or removal, and detach. Member actions SHALL include the actor; scheduled and adapter events SHALL identify the system action. Events SHALL NOT contain TXT tokens or private key material.

#### Scenario: Review domain history
- **WHEN** an org member reads domain history
- **THEN** events appear in creation order with actor or system attribution
- **AND** no event reveals a TXT challenge token or private key
