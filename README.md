# workbench

A software factory. You describe what you want; workbench generates it, builds
it, and deploys it through one standard pipeline. Clients talk to it through a
web UI or an MCP server.

This is a walking skeleton: it runs end to end today with local adapters, and
the adapter traits are where real infrastructure plugs in. See
[docs/architecture.md](docs/architecture.md).

## Quick start

```sh
cargo run -p workbench-server -- serve
# -> http://127.0.0.1:8787
```

Or run the container:

```sh
docker build -t workbench .
docker run --rm -p 8787:8787 -v workbench-data:/data workbench
```

Submit a build from the UI, or over HTTP:

```sh
curl -sS -X POST http://127.0.0.1:8787/api/requests \
  -H 'content-type: application/json' \
  -d '{"prompt":"a landing page for a coffee shop","name":"coffee-shop"}'
```

Poll the returned id; once `deployment` is set, open `/apps/<job-id>/`.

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

Tools: `submit_request`, `get_request`, `list_requests`.

## Configuration

| Variable             | Default          | Purpose                         |
| -------------------- | ---------------- | ------------------------------- |
| `WORKBENCH_ADDR`     | `127.0.0.1:8787` | HTTP bind address (`serve`).    |
| `WORKBENCH_DATA_DIR` | `.workbench`     | Jobs, artifacts, deployed apps. |
| `RUST_LOG`           | `info`           | Log filter (logs go to stderr). |

## Deployment

Every push to `main` runs tests, builds an image, pushes it to the Forgejo
registry, and redeploys the `workbench` custom app on hive (TrueNAS SCALE).
See [docs/deployment.md](docs/deployment.md) for the setup, secrets, and manual
deploy command.

## Layout

```
crates/
  workbench-core/      domain, ports, pipeline, in-memory store
  workbench-adapters/  template agent, static builder, local deployer
  workbench-server/    HTTP API + UI, MCP stdio server, binary
deploy/truenas/        TrueNAS SCALE compose template
scripts/               TrueNAS deploy script + mock-API test
docs/architecture.md   design, contracts, roadmap
docs/deployment.md     CI/CD to hive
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
