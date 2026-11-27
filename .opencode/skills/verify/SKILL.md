---
name: verify
description: Build, test, and smoke-test workbench end to end. Use before opening a PR or after changing the pipeline, adapters, HTTP surface, or MCP surface.
---

# Verifying workbench

Run from the repository root. Stop on the first failure.

## 1. Static checks and tests

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## 2. HTTP pipeline smoke test

Use an ephemeral port and a temp data dir; never reuse `.workbench` or a fixed
port. Clean up the process and directory even on failure.

```sh
set -euo pipefail
PORT=18787
DATA=$(mktemp -d "${TMPDIR:-/tmp}/workbench-verify.XXXXXX")
cargo build -p workbench-server
WORKBENCH_ADDR=127.0.0.1:$PORT WORKBENCH_DATA_DIR="$DATA" \
  ./target/debug/workbench serve >"$DATA/server.log" 2>&1 &
PID=$!
trap 'kill $PID 2>/dev/null || true; rm -rf "$DATA"' EXIT
sleep 0.7

JOB=$(curl -sS -X POST "http://127.0.0.1:$PORT/api/requests" \
  -H 'content-type: application/json' \
  -d '{"prompt":"smoke test page","name":"smoke"}')
ID=$(printf '%s' "$JOB" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')

for _ in $(seq 1 50); do
  STAGE=$(curl -sS "http://127.0.0.1:$PORT/api/requests/$ID" \
    | python3 -c 'import json,sys; print(json.load(sys.stdin)["stage"])')
  if [ "$STAGE" = "deployed" ] || [ "$STAGE" = "failed" ]; then break; fi
  sleep 0.1
done
[ "$STAGE" = "deployed" ]
curl -fsS "http://127.0.0.1:$PORT/apps/$ID/" | grep -q "smoke test page"
```

## 3. MCP smoke test

```sh
MCP_DATA=$(mktemp -d "${TMPDIR:-/tmp}/workbench-mcp.XXXXXX")
printf '%s\n' \
 '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"verify"}}}' \
 '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
 '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
 '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"submit_request","arguments":{"prompt":"mcp smoke"}}}' \
 | WORKBENCH_DATA_DIR="$MCP_DATA" ./target/debug/workbench mcp 2>/dev/null
rm -rf "$MCP_DATA"
```

Expect `serverInfo.name == "workbench"`, three tools, and a queued job from
`submit_request`. MCP stdout must contain only JSON-RPC lines.

## What this covers

- Pipeline transitions and terminal state (unit tests).
- Artifact validation and HTML escaping (unit tests).
- MCP handshake, tool listing, submission, invalid input (unit tests).
- Real binary: HTTP submit, deploy, served page, MCP stdio (steps 2-3).
