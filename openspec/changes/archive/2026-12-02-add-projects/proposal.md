# Proposal

## Why

Workbench currently treats every request as a one-shot job: `POST /api/requests`
creates a new UUID, the pipeline generates, builds, and deploys it under that
UUID, and the job lives only in process memory. A caller cannot iterate on an
app it already created, every rebuild gets a new URL, and a restart loses all
history.

Users need a durable, named **project** they can keep asking changes for. A
project owns one git repository and one stable deployment URL, while each
request becomes an attempt recorded as a commit and as a job in the project's
history.

## What Changes

- Add a `Project` aggregate with a stable UUID and a unique slug. Projects own a
  git repository and a stable deployment URL.
- Turn `Job` into an **attempt** that belongs to exactly one project
  (`project_id` is required). Attempts keep the existing stage/log/deployment
  fields and pipeline.
- Make the HTTP API project-first:
  - `POST /api/projects` creates a project (and its repository).
  - `GET /api/projects` and `GET /api/projects/:id` read projects.
  - `POST /api/projects/:id/attempts` starts an attempt on an existing project.
  - `GET /api/projects/:id/attempts` lists a project's attempts.
  - `GET /api/attempts/:id` polls one attempt.
- **BREAKING**: remove `POST /api/requests`, `GET /api/requests`, and
  `GET /api/requests/:id`. There is no endpoint that creates a project
  implicitly, and no compatibility alias.
- Back every project with a git repository. Project creation provisions the
  repository; every attempt writes generated files into that project's working
  tree, commits them, and pushes. Repository host, organization, name prefix, and token
  come from the environment. Generated repositories live in that organization,
  never in a user namespace. A local bare-repository adapter backs development
  and tests when Forgejo is not configured, so tests need no credentials.
- Serve each project at `/apps/projects/<slug>/`. **BREAKING**: remove the
  `/apps/<job-uuid>/` routes and per-job deployment URLs. Existing deployed apps
  and on-disk layouts are not migrated.
- Move persistence for projects and attempts to SQLite on the data volume.
  **BREAKING**: remove the in-memory store; a fresh database and disk layout are
  expected, and existing jobs are not migrated. Attempts survive restart.
- Restructure MCP around projects: tools to create, list, and get projects;
  tools to submit an attempt on a project (requiring `project_id`), list a
  project's attempts, and get one attempt. **BREAKING**: the job-shaped
  `submit_request`/`get_request`/`list_requests` tools are removed; the new
  tools are `submit_attempt`, `get_attempt`, and `list_attempts`.
- Keep `TemplateAgent` deterministic: it still overwrites project files on every
  attempt, now inside the project's git working tree, so each attempt is a
  commit.
- Keep the security posture: no auth, database and repositories are
  trusted-local.

## Capabilities

### New Capabilities

- `projects`: project identity, slug allocation, creation/read/list over HTTP,
  and the stable deployment URL a project owns.
- `attempts`: attempts within a project, the project-first request endpoint,
  pipeline stages and logs, and attempt failure semantics.
- `project-repositories`: git repository provisioning per project, commit and
  push on every attempt, Forgejo configuration, and the credential-free local
  bare-repository adapter.
- `persistence`: durable SQLite storage for projects and attempts across
  restarts on the data volume.
- `app-hosting`: serving a project's current deployment at
  `/apps/projects/<slug>/` with the existing path-safety guarantees.
- `mcp-surface`: the project-first MCP tools and their attempt submission
  contract.

### Modified Capabilities

None. The repository has no existing specs; all behavior above is described by
the new capabilities.

## Impact

- **Code**: `workbench-core` (domain, ports, factory, store), `workbench-adapters`
  (new repository adapter, `LocalDeployer`, `TemplateAgent`), and
  `workbench-server` (HTTP routes, MCP tools, wiring in `build_factory`).
- **APIs**: HTTP and MCP surfaces break as described; no compatibility layer.
- **Configuration**: new environment variables for Forgejo host/organization/repo
  prefix/token and the local repository root, plus the SQLite database location
  under `WORKBENCH_DATA_DIR`.
- **Dependencies**: a SQLite driver and git support (library or `git` binary)
  are needed; the exact choice belongs in design.
- **Docs**: `README.md`, `docs/architecture.md`, the on-disk layout, and the
  `verify` skill describe the current job/UUID model and must be updated.
- **Data**: no migration. A fresh `WORKBENCH_DATA_DIR` is required; old
  `jobs/`, `apps/<job-uuid>/`, and in-memory history are abandoned.
