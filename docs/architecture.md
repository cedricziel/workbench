# Architecture

Workbench is a software factory: a request goes in, a running deployment comes
out. Every request follows the same pipeline, and every adapter boundary is a
trait so local stubs can be replaced with real infrastructure without changing
the surfaces or the pipeline.

## Goals

- One standard path for every build: **generate → build → deploy**.
- Two equivalent entry points: a web UI/HTTP API and an MCP server.
- Deployment behind adapters, so Docker, Kubernetes, or a PaaS can be added
  without touching callers.
- A walking skeleton that runs with no credentials and no external services.

## Non-goals (for now)

- Authentication, multi-tenancy, quotas.
- Durable job storage and horizontal workers.
- A real model-backed agent (the current agent is deterministic).
- Container image builds and remote deploys **for generated apps** (the traits
  exist; adapters are next). Workbench itself is already containerized and
  continuously deployed to hive.

## Pipeline

```
client (web / MCP)
      │  submit prompt
      ▼
  FactoryService ──► JobStore (status, logs)
      │
      ├─ Generating : Agent   ─► project on disk (app.json + files)
      ├─ Building   : Builder ─► immutable artifact tree
      └─ Deploying  : Deployer─► running app + URL
                                     │
                                     ▼
                              Deployed (terminal)
```

A job moves `queued → generating → building → deploying → deployed`, or ends in
`failed` with the error recorded. Each transition appends a log line and
persists the job, so any surface sees the same progress.

The pipeline lives in `workbench-core::Factory`; surfaces never call adapters
directly. That is what makes "standard fashion" enforceable: adding a new
surface cannot skip stages.

## Domain model

| Type               | Meaning                                                  |
| ------------------ | -------------------------------------------------------- |
| `BuildRequest`     | `prompt` plus optional `name`.                           |
| `Job`              | Identity, stage, logs, deployment, error, timestamps.    |
| `Manifest`         | Standard app contract written by the agent (`app.json`). |
| `GeneratedProject` | Agent output: directory + manifest.                      |
| `Artifact`         | Build output: immutable directory + manifest.            |
| `Deployment`       | URL, adapter-specific target, adapter name.              |

### App contract

Every generated project contains `app.json`:

```json
{
  "name": "coffee-shop",
  "kind": "static",
  "entry": "index.html",
  "description": "A landing page for a coffee shop"
}
```

Builders and deployers validate the contract (entry exists, path stays inside
the project) instead of guessing from file names. New runtimes add a
`kind` (e.g. `server`) with their own builder.

## Ports and adapters

Traits in `workbench-core::ports`:

```rust
#[async_trait]
pub trait Agent {
    fn name(&self) -> &'static str;
    async fn generate(&self, request: &BuildRequest, dir: &Path) -> Result<GeneratedProject>;
}

#[async_trait]
pub trait Builder {
    fn name(&self) -> &'static str;
    async fn build(&self, project: &GeneratedProject) -> Result<Artifact>;
}

#[async_trait]
pub trait Deployer {
    fn name(&self) -> &'static str;
    async fn deploy(&self, artifact: &Artifact, job: JobId) -> Result<Deployment>;
}

pub trait JobStore { /* insert, get, list, update */ }
```

Current adapters:

| Port       | Adapter         | Behavior                                                           |
| ---------- | --------------- | ------------------------------------------------------------------ |
| `Agent`    | `TemplateAgent` | Writes a static page from the prompt. Deterministic, no API key.   |
| `Builder`  | `StaticBuilder` | Copies to a clean artifact tree, validates `app.json` + entry.     |
| `Deployer` | `LocalDeployer` | Publishes under `$DATA_DIR/apps/<job-id>/`, served by the web app. |
| `JobStore` | `InMemoryStore` | Process-local. Jobs are lost on restart.                           |

Wiring lives in `workbench-server::build_factory`. Replacing an adapter is a
one-line change there; no surface or pipeline code moves.

### Planned adapters

- **Agent:** model-backed generation (tool loop + repository checkout),
  emitting projects that satisfy the same contract.
- **Builder:** container image builds; per-kind buildpacks.
- **Deployer:** Docker/Podman local runtime, Kubernetes, Fly/Render-style PaaS.
- **JobStore:** SQLite/Postgres with a job queue for external workers.

Deployers return a URL the client can open. For remote adapters that URL is
absolute; the local adapter returns a path served by the factory itself.

## Surfaces

Both surfaces share one `Factory` instance and the same adapters.

### HTTP API + UI

| Method | Path                | Purpose                              |
| ------ | ------------------- | ------------------------------------ |
| GET    | `/`                 | Minimal build console (polling UI).  |
| GET    | `/api/health`       | Liveness + job count.                |
| POST   | `/api/requests`     | `{ "prompt", "name"? }` → `201 Job`. |
| GET    | `/api/requests`     | All jobs, newest first.              |
| GET    | `/api/requests/:id` | One job.                             |
| GET    | `/apps/:id/*`       | Serve a locally deployed app.        |

### MCP (stdio)

Tools:

| Tool             | Arguments         | Result                        |
| ---------------- | ----------------- | ----------------------------- |
| `submit_request` | `prompt`, `name?` | Job JSON (queued).            |
| `get_request`    | `id`              | Job JSON with stage/logs/URL. |
| `list_requests`  | —                 | Job array, newest first.      |

Transport is line-delimited JSON-RPC 2.0 (`initialize`, `tools/list`,
`tools/call`; notifications are not answered). Logs go to stderr so stdout
stays protocol-clean. The server reports protocol version `2024-11-05`.

Example MCP client config:

```json
{
  "mcpServers": {
    "workbench": {
      "command": "/path/to/workbench",
      "args": ["mcp"],
      "env": { "WORKBENCH_DATA_DIR": "/path/to/data" }
    }
  }
}
```

## On-disk layout

```
$WORKBENCH_DATA_DIR/
  jobs/<job-id>/app/      generated project
  jobs/<job-id>/build/    build artifact
  apps/<job-id>/          deployed app served at /apps/<job-id>/
```

## Deploying workbench itself

Workbench is a container image built from the repository `Dockerfile`, served
by a TrueNAS SCALE custom app on hive. CI runs on every push to `main`:
tests, image build, push to the Forgejo registry, then
`app.redeploy` followed by a wait for `RUNNING`.

This is deliberately separate from the `Deployer` port: the port deploys
_factory output_, while this pipeline deploys _the factory_. They share the
same principle — one standard path, configured in one place. Details and
secrets are in [deployment.md](deployment.md).

## Failure semantics

- Adapter errors are wrapped per stage (`Agent`, `Build`, `Deploy`) and stored
  on the job; the job ends `failed`.
- Empty prompts are rejected before a job is created (HTTP `400`, MCP tool
  error).
- Artifact paths are validated against traversal; symlinks are not followed in
  the served tree (`canonicalize` + prefix check).
- A failed job never reports a deployment.

## Security posture

The skeleton assumes trusted local use. Before exposing it:

- Sandbox the agent and build steps (no host credentials, resource limits).
- Add auth to HTTP and MCP, and authorization per job.
- Replace in-memory storage with durable, access-checked storage.
- Put deploys behind the same auth and review generated content.

## Roadmap

1. Model-backed agent emitting the standard contract.
2. Container builder + Docker deploy adapter.
3. Durable store and a real queue (workers, retries, cancellation).
4. Auth, quotas, per-user namespaces.
5. Deployment history, rollback, and per-app logs.
