# App contract

Every generated project contains a root `workbench.app.toml` file. It is the
only runtime contract; do not write `app.json` or a separate kind or entry
field. Version 1 declares the runtime kind, port, and health check. `kind` is
`static` or `web`; an HTTP health check includes a safe absolute `path`, while
a TCP check does not. Optional `env` entries declare uppercase environment
names and their `string`, `integer`, or `boolean` type. Use `[[secrets]]` for
secret values.

```toml
version = 1
kind = "static"
port = 8080

[health_check]
kind = "http"
path = "/health"

```

For `kind = "static"`, a root `index.html` is required.

Services and secrets are optional. To request managed resources, add entries
like these:

```toml
version = 1
kind = "web"
port = 8080

[health_check]
kind = "http"
path = "/health"

[[services]]
name = "database"
kind = "postgres"

[[services]]
name = "uploads"
kind = "object-storage"

[[secrets]]
name = "PAYMENTS_KEY"
scope = "org"

[[secrets]]
name = "MAPS_KEY"
scope = "project"
```

Optional `[resources.requests]` and `[resources.limits]` fields accept
`cpu_millis`, `memory_mib`, `processes`, and `storage_mib`. Each defaults to
1000, 512, 128, and 1024 respectively. Limits must be at least their requests
and cannot exceed 4000 CPU millicores, 4096 MiB memory, 512 processes, or 4096
MiB storage. Unknown keys, unsafe paths, and duplicate environment names fail
the attempt before building. Invalid service declarations and generated
environment name collisions fail before provisioning.

The factory generates `WORKBENCH_SERVICE_DATABASE_DATABASE_URL` for Postgres.
Object storage generates `WORKBENCH_SERVICE_UPLOADS_ENDPOINT`,
`WORKBENCH_SERVICE_UPLOADS_BUCKET`, `WORKBENCH_SERVICE_UPLOADS_ACCESS_KEY_ID`,
and `WORKBENCH_SERVICE_UPLOADS_SECRET_ACCESS_KEY`. Secret references use their
declared name as the environment variable. Service names are lowercase and
unique; secret and environment variable names use uppercase letters, digits,
and underscores. Service names are at most 32 characters and may use either
hyphens or underscores, but not both; separators cannot be doubled or trailing.
An app may declare at most 8 services and 32 secrets. The combined count of
user environment variables and generated service and secret bindings cannot
exceed 64. Duplicate generated names and unsupported kinds fail before
provisioning. Secret scope is explicit; a missing project secret does not fall
back to an org secret.

## What the build checks

For `kind = "static"`, the project must contain a root `index.html`. The
builder copies the project to a clean artifact tree and drops `.git`.

A build failure ends the attempt `failed`. The live app is not touched.

## What gets served

The deployer serves the artifact tree at the project URL
(`/apps/projects/<slug>/`). Paths with `..` and symlinks that leave the
version directory are rejected. A missing file is a `404`.

## Limits of the current agent

The built-in agent is deterministic. It writes `index.html`,
`workbench.app.toml`, and `README.md`, and shows the prompt text on the page. It does not interpret the
prompt as a design brief. Planned model-backed generation will use the same
contract. Do not promise features the page cannot have: `static` means no
server code.
