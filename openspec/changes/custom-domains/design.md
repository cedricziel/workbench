# Design

## Context

`oci-build-and-deploy` adds an `Ingress` port for production and attempt-preview hosts on a separately configured apps domain. It expects operator-provisioned wildcard TLS and explicitly leaves customer domains to this change. `workflow-gates` treats a preview as an attempt-scoped staged candidate. Org membership, `Factory`, the shared operation registry, and the fresh-schema Store provide the control-plane boundaries. See proposal.md for the motivation and the spec deltas for externally visible behavior.

The current checkout includes the merged OCI plan, but its ingress adapter is not yet implemented. This change is planned against that port contract; its route and certificate tasks depend on the OCI ingress port landing first. The plan does not depend on the parallel `managed-services` change.

## Goals / Non-Goals

**Goals:**

- Make hostname ownership, certificate readiness, and route eligibility explicit domain states coordinated by `Factory`.
- Keep DNS, ACME, and ingress behavior behind ports that can be tested without public DNS, public ACME, or a reverse proxy.
- Ensure a route cannot outlive the ownership proof or its certificate, and detach cannot release a hostname before route removal.

**Non-Goals:**

- Customer DNS-provider API credentials or automatic DNS record writes.
- Wildcard domains, arbitrary path routing, preview domains, or custom factory domains.
- A dependency on the managed-services plan or its `SecretStore` port.
- Serving customer apps from the factory origin.

## Decisions

### 1. Treat a domain as a globally reserved claim with a state machine

Normalize hostnames to lowercase IDNA ASCII, remove a final dot, and reject URL syntax, IP literals, wildcard names, single-label names, public suffixes, the factory origin, and the configured apps base domain. Keep a database uniqueness constraint on the normalized hostname across pending, verified, ownership-lost, and detaching rows. The project limit is five domains.

Use explicit ownership states (`pending`, `verified`, `verification-required`, `detaching`) and separate TLS states (`pending`, `ready`, `renewal-due`, `rate-limited`, `failed`). `Factory` owns transitions; an adapter cannot mark a hostname verified by itself. A monotonic domain generation/version is checked before route activation so a delayed ACME response cannot re-enable a route after detach or ownership loss.

**Rejected:** Scope uniqueness to an org. One hostname must not be claimable by two tenants. Releasing a claim as soon as TXT proof disappears would let another tenant race the previous owner while their DNS still pointed at the platform.

**Rejected:** Store one status enum for verification, certificate, and routing. Those lifecycles fail independently and need distinct member-visible remediation.

### 2. Verify with a DNS TXT challenge and retain the proof for scheduled checks

Generate a 256-bit random token for `_workbench-challenge.<hostname>`. Return the token only in the authenticated attach or challenge-replacement response and persist only its SHA-256 digest. The initial pending challenge expires after 24 hours. Once verified, the token becomes the ongoing ownership proof and remains current until detach; scheduled checks compare the DNS answer's digest with the stored digest at least every 24 hours.

Use an injected `DnsResolver` port for exact TXT lookup. A definitive answer that the TXT proof is absent or mismatched (NXDOMAIN, no matching record) fails closed: remove any route immediately, mark verification required, and keep the global claim reserved. A lookup that cannot complete (timeout, SERVFAIL, network error) is retried with backoff and keeps the existing route for a grace period of one hour from the first failed check; if no check succeeds within the grace period, the route is removed as for a definitive failure. Dangling-domain takeover depends on the record no longer proving ownership, which a definitive answer shows; a resolver outage does not, so it should not take a verified customer domain offline immediately. A successful manual check may restore verification. The scheduler records attempt time and result and uses a store lease or equivalent claim to avoid duplicate work across server processes.

**Rejected:** Use HTTP validation for ownership. A hostname can point at ingress before its owner controls the DNS zone, and HTTP validation would conflate ownership with ACME reachability. Use DNS-provider APIs to write TXT records. Customers should retain DNS control and the factory should not need their provider credentials.

### 3. Use ACME HTTP-01 for certificates

Use ACME HTTP-01 after DNS ownership is verified. For the challenge path only, ingress serves the ACME response and does not send other requests for that hostname to an app. This avoids collecting customer DNS-provider credentials and works for both subdomains and apex domains once A/ALIAS records direct traffic to the configured ingress. Require inbound HTTP reachability for issuance and renewal.

Configure the directory and account identity with `WORKBENCH_ACME_DIRECTORY_URL` and `WORKBENCH_ACME_EMAIL`; default the directory to Let's Encrypt production. Keep ACME implementation behind an `AcmeIssuer` port. Unit and ordinary CI tests use a fake issuer configured with the ACME staging directory identifier; an opt-in Pebble test overrides the directory URL to its local test endpoint.

Start renewal 30 days before expiry. Respect `Retry-After`, serialize issuance per hostname, and use bounded exponential backoff with jitter so repeated errors or rate limits do not create an order storm. Expose sanitized error, retry time, and rate-limit state to members. A still-valid certificate keeps its route during renewal retries; expiry removes the route.

**Rejected:** Use DNS-01 as the default. It requires a DNS API integration for every supported provider, grants broader DNS credentials, and conflicts with the initial no-credential design. Offer it only in a future provider-specific extension if HTTP-01 proves insufficient.

### 4. Separate the DNS resolver, ACME issuer, and Ingress responsibilities

Add a `DnsResolver` port for TXT and routing-record lookups and an `AcmeIssuer` port for certificate order, authorization, renewal, and sanitized failures. Extend the planned `Ingress` port with challenge-response, certificate installation, route creation, and route removal operations. `Factory` composes those ports and writes state through `Store`; surfaces never choose adapters.

Issue a certificate, install it, recheck current ownership and domain generation, then create the app route. Routing is idempotent by hostname and project deployment. Detach first enters `detaching`, removes the route, deletes installed certificate material, and only then releases the hostname claim. If adapter removal fails, keep the claim and retry cleanup instead of allowing a second project to route it.

**Rejected:** Let the HTTP handler invoke DNS, ACME, or ingress adapters directly. That would make authorization and cross-tenant claim rules surface-dependent. Put ACME issuance inside the reverse-proxy adapter. Keeping the issuer separate lets core orchestration test rate limits and failures without a specific proxy.

### 5. Encrypt certificate keys without relying on managed services

Encrypt certificate private keys before persistence with an operator-provided 256-bit key from `WORKBENCH_CERT_ENCRYPTION_KEY`. Validate the key at startup when custom-domain TLS is enabled. Keep the key outside the database and never log or return plaintext key material. No `SecretStore` dependency is introduced; cert encryption is part of this ingress lifecycle.

**Rejected:** Store cert material on the ingress host only. That prevents reliable restart recovery and reconciliation. Reuse managed-services `SecretStore`. That change is being planned in parallel and must not block this lifecycle.

### 6. Give customers DNS guidance but do not write their records

For `www.example.com`, show `_workbench-challenge.www.example.com` and a CNAME to the project's stable configured apps hostname. For `example.com`, show the configured ingress A-record addresses and mention ALIAS/ANAME only where the DNS provider supports it. Validate the TXT ownership proof independently of the routing records; ACME HTTP-01 then confirms that HTTP reaches ingress.

**Rejected:** Recommend an apex CNAME. DNS providers vary in flattening behavior and it is not portable. Automatically probe a single assumed ingress address. The configured reverse proxy may expose several addresses or an anycast endpoint, so addresses come from operator configuration.

### 7. Make management HTTP-only and retain append-only audit events

Register project-scoped list, attach, verify, challenge-replacement, detach, and history operations in the shared operation registry with no MCP tool names. Any authenticated member of the owning org may manage the project's domains, matching existing project member capabilities. Resolve project ownership from stored records and return `404` for foreign projects. Return the TXT token only from operations that issue it; list and history responses expose states, DNS instructions, certificate expiry, and retry details only.

Append audit events for member and system transitions. Store actor or system attribution and state changes, but never tokens, private keys, or raw ACME account credentials. Do not treat the audit log as the mutable domain row's history source; use it for review and diagnostics.

**Rejected:** Add domain mutation MCP tools. A model does not need to own a domain, and the existing registry allows HTTP-only control-plane operations. Allow org admins only. Current project access intentionally gives every org member project actions; this plan follows that policy.

### 8. Test adapter boundaries with fakes, then opt into Pebble

Ordinary CI uses a deterministic fake DNS resolver, fake ACME issuer, fake ingress, and fake clock. Test domain normalization, uniqueness races, challenge expiry and replacement, resolver-negative and resolver-error handling, renewal backoff, ACME rate limiting, stale responses, certificate encryption, route ordering, restart reconciliation, and detach retry behavior. An explicitly enabled integration suite may run Pebble and a local ingress adapter; it must not use the public ACME production directory.

**Rejected:** Make public ACME or real DNS a CI dependency. That is flaky, consumes rate limits, and requires secrets. Keep integration tests opt-in with clear skip conditions.

## Resolved Defaults

- Ownership proof: DNS TXT at `_workbench-challenge.<hostname>` with a 256-bit random token; pending challenge expiry is 24 hours.
- Reverification: every 24 hours; negative or failed DNS lookup removes the route immediately and marks verification required. The claim stays reserved until detach.
- Domain cap: five hostnames per project.
- Hostname canonicalization: lowercase IDNA ASCII, strip one trailing dot, reject wildcards, IP literals, public suffixes, single-label hosts, factory hostnames, and apps base-domain names.
- TLS: ACME HTTP-01; production directory defaults to Let's Encrypt, set by `WORKBENCH_ACME_DIRECTORY_URL`; tests use a fake issuer and the staging directory identifier, with Pebble behind opt-in integration configuration.
- Renewal: start 30 days before expiry, respect `Retry-After`, and use bounded backoff with jitter; retain a still-valid route while retrying, remove it at expiry.
- Certificate storage: encrypt private keys at rest with a 256-bit operator key from `WORKBENCH_CERT_ENCRYPTION_KEY`; no managed-services dependency.
- DNS guidance: subdomain CNAME to the project apps hostname; apex A records to configured ingress addresses or provider-specific ALIAS/ANAME.
- Preview: never use custom domains; previews remain on attempt-scoped apps hosts.
- Management: any org member with project access; HTTP-only writes and reads, with no MCP tools.
- Audit: append-only events for claim, verification, certificate, route, and detach transitions; never include challenge or private-key material.

## Risks / Trade-offs

- **A resolver outage outlasts the grace period** → the route is removed after one hour without a successful check; surface the precise failed check and let an authorized member verify again. Definitive missing or mismatched proof still removes the route immediately, so the grace period does not widen the takeover window.
- **HTTP-01 can be blocked by customer firewalls or a proxy misroute** → show an actionable ACME state, check challenge routing with fake and opt-in ingress tests, and allow DNS-01 only as a future provider-specific extension.
- **Encryption-key loss makes stored certificates unusable** → require explicit operator backup of the configured key and fail startup clearly if encrypted material cannot be decrypted; never silently regenerate it.
- **ACME limits can delay recovery after repeated failures** → serialize per-host orders, honor `Retry-After`, back off, and expose rate-limit retry time.
- **Store and ingress can disagree after a crash** → make route and certificate operations idempotent, retain `detaching` claims until cleanup succeeds, and reconcile routes from verified, certificate-ready records before accepting traffic.
- **An ACME response can arrive after detach or ownership loss** → compare the domain generation and verification state before installing material or creating a route.

## Migration Plan

Land this after the OCI change establishes the `Ingress` port. Add domain and audit data to the repository's fresh/current schema with no legacy aliases or domain import. Roll out the new schema and code together; enable ACME and custom-domain routes only when the directory, encryption key, and ingress addresses are configured. On rollback, disable custom-domain operations and remove routes before restoring the previous image. Keep the encryption key and required certificate material available until all custom-domain routes are removed.

## User Questions

These are review questions, not blockers; the listed defaults define the initial implementation contract.

- Is a hard limit of five domains per project sufficient? **Default:** five.
- Is a one-hour grace period for incomplete DNS lookups right? **Default:** yes; definitive missing or mismatched proof removes the route immediately, while timeouts and resolver errors keep it for up to one hour.
- Should the first release include a second certificate path for customers whose hosts cannot pass HTTP-01? **Default:** no; ship HTTP-01 and revisit DNS-01 only with a specific provider and credential model.
- Are operator-configured ingress A-record addresses an acceptable apex setup? **Default:** yes; also document provider-specific ALIAS/ANAME.
