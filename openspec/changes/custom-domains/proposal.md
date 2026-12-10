# Proposal

## Why

Organizations need to publish a project's production deployment on a domain they control without moving generated customer code onto the factory origin. The `Ingress` port from `oci-build-and-deploy` can route and terminate TLS, but it does not yet verify domain ownership or manage customer certificates.

## What Changes

- Let an authenticated org member attach, verify, inspect, and detach production custom domains for projects they can access.
- Verify ownership with a per-domain random DNS TXT challenge, recheck ownership on a schedule, and reserve each normalized hostname to one project across all orgs.
- Route a hostname only after current ownership verification and successful certificate issuance; suspend routes promptly when verification is lost or certificates cannot be renewed.
- Issue and renew certificates through ACME, encrypt private certificate material at rest, and expose actionable verification and TLS lifecycle states.
- Support subdomains using CNAME guidance and apex domains using A or ALIAS records; keep attempt previews on the configured apps domain.
- Enforce per-project domain limits, record domain lifecycle audit events, and test DNS and ACME behavior with fakes in ordinary CI.
- **BREAKING**: Add custom domain records and HTTP management operations to the fresh schema and API without compatibility aliases or legacy data migration.

## Capabilities

### New Capabilities

- `custom-domains`: Ownership verification, project domain lifecycle, TLS issuance, routing eligibility, and audit history.

### Modified Capabilities

- `api-contract`: Register HTTP operations and response schemas for project custom-domain management.
- `app-hosting`: Add verified custom hostnames as production routes while keeping app and preview routing isolated from the factory origin.
- `persistence`: Persist domain claims, challenges, TLS state, limits, and append-only lifecycle audit events.

## Impact

- **Code**: `workbench-core` domain types, DNS and ACME ports, `Factory` orchestration; `workbench-adapters` resolver, ACME and `Ingress` integrations; `workbench-server` configuration, HTTP API, and console; Postgres schema and tests.
- **Configuration**: ACME directory and account settings plus an encryption key for stored certificate material; production uses the configured ACME directory and CI fakes use the ACME staging directory.
- **Security**: Actor-resolved project authorization, global hostname uniqueness, no routing before both verification and TLS readiness, DNS re-verification, and encrypted private keys.
- **Out of scope**: Preview custom domains, DNS provider API credentials, wildcard customer domains, managed service provisioning, billing, and factory self-deployment.
