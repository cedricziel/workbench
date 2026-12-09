# Design

## Context

`Identity` already carries subject, username, email, display name and provider
groups, and a middleware resolves it for every protected route. Nothing uses it
for authorization: projects, attempts and the board are global. MCP is worse —
the toolset holds `Factory` and nothing else, and the only credential is
`WORKBENCH_AUTH_API_TOKENS`, a comma-separated environment variable.

This is the first slice that cannot be undone by editing a route: it owns the
database layout, the URL scheme and the credential model.

## Goals / Non-Goals

**Goals:**

- A person can create an org, invite someone, and see only that org's projects.
- Every HTTP and MCP call has an actor, and every org-scoped read checks
  membership below the handler.
- One project name per org, with app URLs and repositories that follow it.

**Non-Goals:**

- Quotas and the usage ledger. Nothing meters tokens or sandbox seconds yet.
- Per-project grants, self-service signup, domain auto-join, app subdomains.
- Adopting the current database.

## Decisions

### 1. Fresh database, no adoption

Org ownership is a required column, and a migration from global projects would
leave every existing row with a guessed owner. The repo rule is that a fresh
database is the upgrade path, so the deployment starts empty and the first org
is created through the new flow.

Alternative: a bootstrap org from config. Rejected: it is a data migration in
disguise, and it invents an owner nobody chose.

### 2. Any signed-in person creates an org and becomes its owner

`POST /api/orgs` requires only authentication. No operator step: the operator
role is a deployment role, and blocking org creation on it would keep the
factory single-tenant. The first person to sign in can create the first org.

### 3. Three roles, one owner minimum

| Role   | Can                                                                          |
| ------ | ---------------------------------------------------------------------------- |
| member | Read the org, create projects, work on every project in it.                  |
| admin  | Member plus invite and remove members, rename the org, manage every project. |
| owner  | Admin plus grant admin or owner, transfer ownership, delete the org.         |

Only an owner changes a role. An admin removes members, never admins. The last
owner cannot be removed or demoted; the request returns `409`.

Alternative: admin can promote members. Rejected: promotion is the one action
that changes who can delete the org.

### 4. Invite links instead of pre-registration

An invite is a row with a hashed single-use token, a role, a creator and an
expiry. The creator sees the raw token and link once; the list shows only
metadata. Redemption adds the authenticated caller as a member:

- unknown token → `404`
- expired or already redeemed → `410`
- caller already a member → `409` with the existing role

Expiry is 168 hours, fixed. Invites are revocable by an admin before use.

Alternative: admins add a membership by OIDC subject. Rejected: an admin cannot
know a colleague's subject before they sign in, so the first invite always
fails.

### 5. Per-user API tokens replace the static token list

`ApiToken` holds a subject, a name, a SHA-256 hash, and a revocation time. A
signed-in person creates one at `POST /api/tokens` and sees the raw value once.
Bearer authentication hashes the presented value, looks up the row, and
resolves the same `Identity` the person would have in a session.

The environment list is removed, which is breaking for CI and the deploy script.
The deploy token becomes an ordinary token created once and stored as a secret.

Alternatives: keep the static list and bind each entry to a subject. Rejected:
the environment cannot be changed by the customer who needs a token, and a
shared identity defeats the membership check anyway.

### 6. Collection routes nest; item routes stay by UUID

Project creation and listing move under the org:

- `POST /api/orgs/:org_id/projects`
- `GET /api/orgs/:org_id/projects`

Every project-scoped route keeps its current shape, `/api/projects/:id/...`,
because the UUID is globally unique and the route resolves the project's org and
checks membership. The alternative — nesting attempts, board, stages and work
items under the org — rewrites roughly forty routes and every tool argument for
no additional safety.

A project response gains `org_id` and an `url` of `/apps/<org>/<project>/`.

### 7. Slugs are per org; repositories carry both

Project slugs are unique within their org, not globally, so two orgs can both
have `coffee-shop`. Repository names stay globally unique by joining the parts:
`<prefix><org-slug>-<project-slug>`. App URLs are `/apps/<org-slug>/<slug>/`.

Org slugs are global and use the project slug rules: lowercase ASCII,
hyphen-separated, at most 48 characters.

### 8. Actor resolution is one path

The HTTP middleware resolves `Identity` and then the caller's memberships, and
attaches an `Actor` to the request. The MCP HTTP transport resolves the same
actor from the bearer token. Stdio has no credential, so it uses
`WORKBENCH_STDIO_SUBJECT` and the memberships stored for that subject; with no
membership, org-scoped tools return an error instead of guessing.

`Toolset` takes the actor alongside `Factory`. No handler reads the actor from a
body or a header.

### 9. Non-members see `404`

A project, org or member outside the caller's orgs returns `404`, not `403`.
Existence is not disclosed. This matches the discovery change's rule and keeps
the two consistent.

### 10. The registry's optional surfaces move here

Token creation, invite acceptance and revocation are console and HTTP actions,
not MCP tools. That requires the registry entry to carry an optional HTTP method
and an optional tool name, which `product-discovery` also needs for its batch.
It lands here because this change needs it first; `product-discovery` then only
adds its operations.

## Delivery

One change, three pull requests:

1. Orgs, memberships, invites, actor threading, tokens, registry model.
2. Projects under orgs: `org_id`, per-org slugs, nested collection routes,
   repository naming.
3. App URLs, console org switcher, docs and the verify skill.

## Risks / Trade-offs

- **Token bootstrap.** Removing the environment token list leaves CI without a
  credential until someone creates one. The deployment doc gets a one-time
  `create_token` bootstrap step.
- **Invite leakage.** A link is a bearer credential for joining an org. It is
  single-use, expires in a week, and can be revoked, but anyone holding it can
  join as the invited role.
- **Slug collisions in repositories.** Two orgs with the same slug cannot exist,
  and the combined repository name is still capped.
- **`404` hides mistakes.** An admin who mistypes an org id sees "not found",
  not "forbidden". The error text names the id, which is enough to debug.
- **Fresh database.** The live instance loses its projects. That is the
  accepted cost of the rule.

## Open Questions

- Whether app URLs eventually move to per-org subdomains. The path scheme is
  compatible with either.
- Whether an org can be restored after soft delete, and for how long.
- Whether tokens need scopes or expiry. Neither exists in this slice.
