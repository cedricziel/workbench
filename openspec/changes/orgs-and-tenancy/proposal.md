# Proposal

## Why

The factory is single-tenant in everything but name. Every project is global, the
lever is a slug, the API token is one static string from an environment
variable, and the MCP toolset has no idea who is calling. One operator can use
it; a second customer cannot, because there is no ownership to check and no
namespace to put them in.

This change makes ownership real: orgs with members and roles, project
ownership, per-org project slugs, per-user API tokens, and an actor threaded
into every HTTP handler and MCP call.

## What Changes

- Add `Org` records with a globally unique slug; any signed-in person creates
  one and becomes its owner.
- Add `Membership` records with `owner`, `admin` and `member` roles.
- Add single-use invite links with an expiry, created by admins and redeemed by
  a signed-in person.
- Replace the static `WORKBENCH_AUTH_API_TOKENS` credentials with per-user API
  tokens stored hashed in the database, created and revoked by their owner.
- Resolve an `Actor` on every protected request and pass it into the MCP
  toolset; stdio uses a configured subject.
- Give projects an `org_id`, make slugs unique per org, create and list them
  under `/api/orgs/:org_id/projects`, and keep item routes by UUID with a
  membership check.
- Change deployment URLs to `/apps/<org-slug>/<project-slug>/`.
- Name repositories `<prefix><org-slug>-<project-slug>`.
- Add the org switcher to the console shell.
- Move the registry's optional-surface model forward from `product-discovery`,
  because token and invite operations are console-only.

**BREAKING**: project creation and listing move, app URLs move, and the
database is recreated. Existing projects, boards, threads and deployments on
the live instance are not adopted. There is no migration.

## Capabilities

### New Capabilities

- `orgs-and-tenancy`: orgs, memberships, roles, invites, actor resolution, and
  cross-org isolation.

### Modified Capabilities

- `authentication`: per-user API tokens replace the static token list.
- `projects`: org ownership, per-org slugs, nested collection routes, org-first
  deployment URLs.
- `app-hosting`: app URLs become `/apps/<org>/<project>/`.
- `project-repositories`: repository names carry the org.
- `persistence`: org, membership, invite and token tables.
- `api-contract`: the registry gains optional surfaces and org operations.
- `mcp-surface`: org and member tools; project tools take an org.
- `kanban-console`: the org switcher in the shell.
- `project-workspace`: the sidebar lists the selected org's projects.

## Impact

- **Code**: `workbench-core` (org domain types, `Store`, `Actor`, token type),
  `workbench-server` (auth middleware resolves membership, Toolset takes the
  actor, org routes, nested project routes, app URL serving),
  `workbench-adapters` (repository naming), `store.rs` (tables).
- **Config**: remove `WORKBENCH_AUTH_API_TOKENS`; add
  `WORKBENCH_STDIO_SUBJECT`.
- **Docs**: `docs/architecture.md`, `README.md`, `docs/deployment.md` (token
  bootstrap), the `verify` skill.
- **Out of scope**: quotas and the usage ledger, per-project grants,
  self-service signup, domain auto-join, and app subdomains.
