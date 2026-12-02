# workbench

A software factory. You describe a project; workbench generates it, builds it,
and deploys it through one standard pipeline. Every project owns a git
repository and a stable URL, and every request is an **attempt** recorded as a
commit in that project's history.

Clients talk to it through a conversational console, an HTTP API, or an MCP
server. This is a walking skeleton: it runs end to end with local adapters, and
the adapter traits are where real infrastructure plugs in. See
[docs/architecture.md](docs/architecture.md).

## Quick start

```sh
cd ui && pnpm install && pnpm build && cd ..
cargo run -p workbench-server -- serve
# -> http://127.0.0.1:8787
```

The console needs a model to hold a conversation; set
`WORKBENCH_MODEL_BASE_URL`, `WORKBENCH_MODEL`, and `WORKBENCH_MODEL_API_KEY`
(see [Configuration](#configuration)). Without them the console still loads,
but `/api/chat` returns `503` and the HTTP/MCP surfaces keep working. Without a
built UI, `/` serves a placeholder with the build command above.

Or run the container, which builds the UI during the image build:

```sh
docker build -t workbench .
docker run --rm -p 8787:8787 -v workbench-data:/data workbench
```

Create a project, then submit an attempt to it:

```sh
PROJECT=$(curl -sS -X POST http://127.0.0.1:8787/api/projects \
  -H 'content-type: application/json' \
  -d '{"name":"Coffee Shop"}')
echo "$PROJECT"

PROJECT_ID=$(printf '%s' "$PROJECT" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
ATTEMPT=$(curl -sS -X POST "http://127.0.0.1:8787/api/projects/$PROJECT_ID/attempts" \
  -H 'content-type: application/json' \
  -d '{"prompt":"a landing page for a coffee shop"}')
ATTEMPT_ID=$(printf '%s' "$ATTEMPT" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
```

Poll the attempt until its `stage` is `deployed`, then open
`/apps/projects/coffee-shop/`:

```sh
curl -sS "http://127.0.0.1:8787/api/attempts/$ATTEMPT_ID"
```

A project's slug is derived from its name and stays fixed. Two projects named
`Coffee Shop` get `coffee-shop` and `coffee-shop-2`, with separate repositories
and URLs. Rename with `PATCH /api/projects/<id>`; delete with
`DELETE /api/projects/<id>`, which hides the project without erasing its data.

Without `WORKBENCH_FORGEJO_HOST`, repositories are bare git repositories under
`$WORKBENCH_DATA_DIR/repos/`, so development and tests need no credentials.

### MCP

Run `workbench mcp` as an MCP stdio server. Example client entry:

```json
{
  "mcpServers": {
    "workbench": {
      "command": "/absolute/path/to/workbench",
      "args": ["mcp"],
      "env": { "WORKBENCH_DATA_DIR": "/absolute/path/to/data" }
    }
  }
}
```

Tools: `get_health`, `create_project`, `list_projects`, `get_project`,
`update_project`, `delete_project`, `submit_attempt`, `list_attempts`,
`get_attempt`, `wait_for_attempt`. `submit_attempt` requires a `project_id` and
a non-empty `prompt`. `get_project` accepts a UUID or a slug. Renaming changes
only the display name; deleting is a soft delete that hides the project and its
app URL while keeping its records, repository, and deployments.

The HTTP API is described by OpenAPI 3.1 at `GET /openapi.json`. The MCP tool
inventory and that document are generated from one operation registry in
`workbench-core::api`, so a new project or attempt operation is published to
both surfaces.

The same toolset is served over Streamable HTTP at `POST /mcp`, so remote agents
can use `http://<host>:8787/mcp` instead of spawning the binary. The endpoint is
stateless and unauthenticated: keep it on a trusted network.

## Console

`/` is an assistant-ui thread next to a project sidebar. The sidebar lists live
projects and lets you create, select, rename, and delete them; the selection is
remembered in the browser and scopes the conversation to that app. The browser
sends messages to `POST /api/chat`; a server-side model tool loop calls the MCP
tools and streams text, tool calls, and build progress back. Conversations are
in memory only; projects and attempts are durable.

Do not expose the console publicly without auth: it spends model tokens and can
start builds.

## Configuration

| Variable                        | Default          | Purpose                                                                                   |
| ------------------------------- | ---------------- | ----------------------------------------------------------------------------------------- |
| `WORKBENCH_ADDR`                | `127.0.0.1:8787` | HTTP bind address (`serve`).                                                              |
| `WORKBENCH_DATA_DIR`            | `.workbench`     | SQLite database, repositories, worktrees, builds, deployments.                            |
| `WORKBENCH_FORGEJO_HOST`        | unset            | Forgejo base URL reachable for API and git; unset selects local bare repositories.        |
| `WORKBENCH_FORGEJO_OWNER`       | —                | Organization that owns generated repositories; it must already exist. Required with host. |
| `WORKBENCH_FORGEJO_REPO_PREFIX` | `workbench-`     | Repository name prefix; the final name is `<prefix><slug>`.                               |
| `WORKBENCH_FORGEJO_TOKEN`       | —                | Forgejo API and push token. Required with host; never logged.                             |
| `WORKBENCH_MODEL_BASE_URL`      | unset            | OpenAI-compatible base URL, e.g. `https://ai.example.com/v1`.                             |
| `WORKBENCH_MODEL`               | —                | Model ID that supports tool calling.                                                      |
| `WORKBENCH_MODEL_API_KEY`       | —                | Model API key; kept server-side and never logged.                                         |
| `WORKBENCH_MODEL_TIMEOUT`       | `60`             | Model request timeout in seconds.                                                         |
| `RUST_LOG`                      | `info`           | Log filter (logs go to stderr).                                                           |

The three `WORKBENCH_MODEL_*` credentials must be set together or not at all. With
no model configured, the console still loads but `POST /api/chat` returns `503`.
The model must implement OpenAI-compatible chat completions with tool calls.

Setting `WORKBENCH_FORGEJO_HOST` without an organization or token fails startup
rather than silently falling back to local repositories. Repositories are
created as `https://<host>/<organization>/<prefix><slug>`, so generated projects
are segregated from personal namespaces and the organization must exist before
the first project is created.

## Deployment

Every push to `main` runs tests, builds an image, pushes it to the Forgejo
registry, and deploys the `workbench` custom app on hive (TrueNAS SCALE) over
the hive MCP server. See [docs/deployment.md](docs/deployment.md) for the
setup, secrets, and manual deploy command.

## Layout

```
crates/
  workbench-core/      domain, ports, pipeline, SQLite store
  workbench-adapters/  template agent, static builder, repository + deploy adapters
  workbench-server/    HTTP API + chat, MCP stdio/HTTP, binary, embedded UI assets
ui/                    Vite + React + assistant-ui console
deploy/truenas/        TrueNAS SCALE compose template
scripts/               hive MCP deploy script + mock-server test
docs/architecture.md   design, contracts, roadmap
docs/deployment.md     CI/CD to hive
openspec/              specs and planned changes
```

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 scripts/test_deploy_truenas.py
```

Behavioral smoke test (server, HTTP pipeline, deployed page, MCP handshake) is
described in `.opencode/skills/verify/SKILL.md`.

Workbench has no database migration path: point `WORKBENCH_DATA_DIR` at a fresh
directory after upgrading from the earlier job-based layout.
