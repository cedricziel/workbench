# Proposal

## Why

`WORKBENCH_FORGEJO_HOST` is the address the workbench container uses to reach
Forgejo. On hive it is `http://192.168.178.6:30142`. The stored clone URL is
built from it, and the project JSON, MCP project payloads, `project.*` events,
and the attempt log line `committed and pushed to <repository_url>` all repeat
it. A private address and port leak in every public response, and the console's
`repository` link points at an address that does not resolve off the LAN.

## What Changes

- **One public reference.** A new optional `WORKBENCH_FORGEJO_PUBLIC_HOST`
  (on hive `https://code.58lab.org`) is the base URL for user-visible
  repository references. It is presentation only: git and the API keep using
  `WORKBENCH_FORGEJO_HOST`.
- **Derived on the way out.** Clients see `repository_url` as
  `<public host>/<owner>/<repo>.git` when the public host is set, and as the
  host-free `<owner>/<repo>` otherwise. The stored clone URL and the domain
  types do not change; no migration.
- **Log line.** The attempt log reads `committed and pushed to <owner>/<repo>`.
- **Invariant.** No HTTP JSON response, MCP result, event frame, attempt log
  line, or attempt `error` contains the configured internal forge host or its
  port, including rows written before this change.
- **Attach round trip.** `repository_url` stays the accepted create field. The
  Forgejo adapter accepts the configured host or the public host and stores the
  internal canonical form.
- **Console.** The `repository` label links to the reference when it is an
  absolute http(s) URL and is plain text otherwise.

## Non-goals

- Making the public host required, or cloning through it.
- Accepting the host-free `<owner>/<repo>` form as `repository_url` input.
- Changing what is stored, or migrating existing rows.

## Impact

Specs: `project-repositories`, `api-contract`, `mcp-surface`. Code:
`workbench-core` (config, `PublicView`, factory), `workbench-adapters`
(Forgejo attach), `workbench-server` (HTTP, MCP, events), the console, deploy
script and docs.
