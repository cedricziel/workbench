# Tasks

Each group is one reviewable PR targeting fewer than 500 changed lines. If a group's measured diff exceeds 500 lines, split that group before implementation. Land groups in order after `oci-build-and-deploy` provides the `Ingress` port. Add behavior tests and the user-facing or operator documentation in the same PR as the behavior they cover.

## 1. Domain model and durable claims (PR 1, <500 changed lines)

- [ ] 1.1 Add failing core tests for IDNA normalization, trailing dots, wildcard/IP/public-suffix rejection, global uniqueness, and the five-domain project cap; verify they fail before implementation.
- [ ] 1.2 Add custom-domain and lifecycle-audit types plus Store operations; verify project and org scope and claim reservation with Store tests.
- [ ] 1.3 Add fresh-schema domain, encrypted-certificate metadata, and append-only audit storage with a unique normalized hostname constraint; verify restart persistence, concurrent claim conflicts, and schema reinitialization.
- [ ] 1.4 Document the new domain and audit data in the persistence design notes; verify documentation matches persisted fields and no migration or legacy read path is described.

## 2. DNS ownership proof and rechecks (PR 2, <500 changed lines)

- [ ] 2.1 Add the `DnsResolver` port and deterministic fake; verify exact TXT lookup behavior and resolver errors with a core adapter-boundary test.
- [ ] 2.2 Add failing tests for 256-bit challenge generation, one-time token response, 24-hour pending expiry, successful proof, failed proof, and replacement challenge; verify tokens are stored as digests only.
- [ ] 2.3 Implement `Factory` verification transitions and scheduled 24-hour rechecks; verify missing or mismatched TXT removes route eligibility immediately, resolver errors keep the route for at most a one-hour grace period, and the hostname stays reserved.
- [ ] 2.4 Add CNAME, A, and provider-specific ALIAS/ANAME guidance generation; verify instructions name the correct TXT record and project apps target in unit tests and docs.

## 3. ACME issuance, encryption, and renewal (PR 3, <500 changed lines)

- [ ] 3.1 Add the `AcmeIssuer` port and fake issuer configured for the ACME staging directory identifier; verify issuance, expiry, sanitized failure, and `Retry-After` results at the adapter boundary.
- [ ] 3.2 Add `WORKBENCH_ACME_DIRECTORY_URL`, `WORKBENCH_ACME_EMAIL`, and `WORKBENCH_CERT_ENCRYPTION_KEY` configuration; verify defaults, malformed values, and missing-key startup failures with config tests.
- [ ] 3.3 Encrypt certificate private keys before Store writes and decrypt them only for ingress installation; verify database bytes are not plaintext and restart recovery works with the configured key.
- [ ] 3.4 Implement 30-day renewal, per-host order serialization, bounded backoff, and rate-limited status; verify no retry precedes `Retry-After`, valid routes survive retry, and expired certificates become unroutable.
- [ ] 3.5 Document ACME configuration, key backup, renewal timing, and staging use; verify examples use no real certificate key and match the parsed configuration names.

## 4. Ingress route lifecycle (PR 4, <500 changed lines)

- [ ] 4.1 Extend the OCI `Ingress` contract for HTTP-01 responses, certificate installation, route creation, and route removal; verify idempotence and hostname/project isolation with a fake ingress contract suite.
- [ ] 4.2 Coordinate verification, issuance, certificate installation, and route creation in `Factory`; verify no route exists before current verification and certificate readiness.
- [ ] 4.3 Add generation checks and detach cleanup ordering; verify stale ACME responses cannot route after ownership loss or detach, and failed route removal retains the claim for retry.
- [ ] 4.4 Verify custom domains always target the active production deployment while preview routes stay attempt-scoped on the apps domain; document the production/preview boundary and test both routes.
- [ ] 4.5 Add an opt-in Pebble plus local-ingress integration test; verify regular CI skips it without external network access or credentials and the integration uses a non-production ACME directory.

## 5. HTTP API and authorization (PR 5, <500 changed lines)

- [ ] 5.1 Add failing registry and route tests for domain list, attach, verify, challenge replacement, detach, and audit history; verify OpenAPI and the MCP inventory contain the planned HTTP-only surface.
- [ ] 5.2 Implement project-scoped handlers using actor-resolved membership; verify foreign projects return `404` and cannot expose hostname ownership, tokens, certificates, or history.
- [ ] 5.3 Return the TXT token only from attach and challenge-replacement operations; verify list, status, history, errors, and logs omit challenge tokens and private key material.
- [ ] 5.4 Verify duplicate hostnames return a non-disclosing `409`, invalid hostnames return `400`, and the sixth project domain is rejected without a partial claim.
- [ ] 5.5 Document route paths, request/response fields, status states, and DNS instructions; verify the examples match generated OpenAPI schemas.

## 6. Console domain management (PR 6, <500 changed lines)

- [ ] 6.1 Add failing console tests for empty, pending, verified, ownership-lost, TLS-failed, rate-limited, and detaching domain states; verify each state has a visible remediation or retry detail.
- [ ] 6.2 Add project domain attach, DNS instruction, verify, challenge replacement, and detach controls; verify the UI sends the registry operations and never renders tokens after the issuing response.
- [ ] 6.3 Show certificate expiry, renewal retry time, and append-only event history; verify private keys and challenge values are absent from rendered details.
- [ ] 6.4 Document the customer domain workflow and apex/subdomain setup in the console help; verify the displayed targets match the generated API instructions.

## 7. End-to-end fake verification (PR 7, <500 changed lines)

- [ ] 7.1 Add a fake-backed end-to-end scenario that attaches, verifies, issues TLS, routes production, loses DNS proof, removes the route, and detaches; verify route order, claim release, and audit history.
- [ ] 7.2 Add the custom-domain smoke path to the verify skill using fake DNS and fake ACME; verify it requires no public DNS, ACME account, or reverse proxy.
- [ ] 7.3 Run focused Rust/API/UI checks and `openspec validate custom-domains --strict`; record concrete outcomes and split any PR group that exceeds 500 changed lines.
