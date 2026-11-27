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

## Layout

```
crates/
  workbench-core/      domain, ports, pipeline, in-memory store
  workbench-adapters/  template agent, static builder, local deployer
  workbench-server/    HTTP API + UI, MCP stdio server, binary
docs/architecture.md   design, contracts, roadmap
```

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Behavioral smoke test (server, HTTP pipeline, deployed page, MCP handshake) is
described in `.opencode/skills/verify/SKILL.md`.
