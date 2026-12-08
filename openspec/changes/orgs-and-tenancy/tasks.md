# Tasks

## 1. Orgs, memberships, invites, actor and tokens (PR 1)

- [x] 1.1 Add org domain types to `crates/workbench-core/src/domain.rs`: `Org`, `Membership`, `Role`, `Invite`, `ApiToken`, `Actor`; verify unit tests cover construction, role ordering, and serde round-trips.
- [x] 1.2 Add the schema: `orgs`, `memberships`, `invites`, `api_tokens`, with unique constraints on org slug, `(org_id, subject)`, and token hash; verify a fresh database creates all four and `USER_VERSION` is bumped.
- [x] 1.3 Implement org create, list, read, rename and soft delete in the store, with an owner membership written in the same transaction as creation; verify tests cover slug allocation, the last-owner guard, and the delete-with-projects conflict.
- [x] 1.4 Implement membership list, role change and removal with the role rules and the last-owner guard; verify tests cover an admin removing a member, an admin failing to remove an owner, and a self-removal with another owner present.
- [x] 1.5 Implement invites: create with a hashed token and 168-hour expiry, list without tokens, revoke, and redeem; verify tests cover a valid redemption, a second acceptance returning `410`, an expired invite, a revoked token, and an existing membership returning `409`.
- [x] 1.6 Implement per-user API tokens: create returning the raw value once, list, revoke, and bearer lookup by hash; verify tests cover authentication as the owner, immediate revocation, and no token value in any response.
- [x] 1.7 Resolve an `Actor` in the auth middleware from the session or token, including the caller's org memberships; verify a request with a session and a request with the owner's token resolve the same actor.
- [x] 1.8 Pass the actor into the MCP `Toolset` and the chat service, and resolve the stdio subject from `WORKBENCH_STDIO_SUBJECT`; verify an stdio call with no membership returns a tool error.
- [x] 1.9 Change `Operation` in `crates/workbench-core/src/api.rs` to carry an optional HTTP method and path plus an optional MCP tool name, require at least one, and support several success statuses; verify the contract tests assert distinct tool names rather than one tool per operation.
- [ ] 1.10 Add the org, member, invite and token operations to the registry and the routes, marking invite and token operations HTTP-only; verify `/openapi.json` contains every path and the MCP inventory contains only the eight org and member tools.
- [ ] 1.11 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`; verify all three pass.

## 2. Projects under orgs (PR 2)

- [ ] 2.1 Add `org_id` to projects and make the slug unique per org instead of globally; scope org deletion to live projects owned by that org. Verify a fresh database enforces the constraint, store tests cover the same slug in two orgs, and org deletion ignores projects in other orgs.
- [ ] 2.2 Move project creation and listing to `/api/orgs/:org_id/projects`, keep item routes by UUID, and check membership from the stored project owner on every project-scoped route; verify a foreign project returns `404` on read, rename, delete and attempt submission.
- [ ] 2.3 Name repositories `<prefix><org-slug>-<project-slug>` in the Forgejo and local adapters; verify two orgs can create the same project name without a repository collision.
- [ ] 2.4 Return `org_id` in the project payload and update the registry components and schemas; verify the contract test compares the new keys.
- [ ] 2.5 Update the project tools: `create_project` and `list_projects` take `org_id`, `get_project` accepts `id` or `org_id` and `slug`; verify the tool errors for a non-member and for an ambiguous lookup.
- [ ] 2.6 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`; verify all three pass.

## 3. App URLs, console and docs (PR 3)

- [ ] 3.1 Serve deployments at `/apps/<org>/<project>/` and redirect the trailing slash; verify the path containment, soft-delete and authenticated-serving tests are updated and pass.
- [ ] 3.2 Require membership for app serving and return `404` for a signed-in non-member; verify the redirect, `401` and `404` cases.
- [ ] 3.3 Add the org switcher to the shell, list the selected org's projects in the sidebar, and clear the project on an org switch; verify a UI test covers one org and several.
- [ ] 3.4 Document the new URLs, the org and role model, and the one-time token bootstrap that replaces `WORKBENCH_AUTH_API_TOKENS` in `README.md`, `docs/architecture.md` and `docs/deployment.md`; verify the deploy script instructions name the bootstrap step.
- [ ] 3.5 Update the `verify` skill with an org smoke test: create an org, invite and accept as a second identity, create a project, inspect the app URL; verify the skill runs end to end.
- [ ] 3.6 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`; verify all three pass.
