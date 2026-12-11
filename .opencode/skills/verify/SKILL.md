---
name: verify
description: Build, test, and smoke-test workbench end to end. Use before opening a PR or after changing the pipeline, adapters, HTTP surface, or MCP surface.
---

# Verifying workbench

Run from the repository root. Stop on the first failure.

## 1. Static checks and tests

```sh
cd ui && pnpm install --frozen-lockfile && pnpm test && pnpm build && cd ..
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 scripts/test_deploy_truenas.py
python3 scripts/test_registry_digest.py
python3 scripts/test_release_check.py
python3 scripts/test_registry_retag.py
python3 scripts/test_release_notes.py
python3 scripts/test_forgejo_release.py
```

The UI build writes into `crates/workbench-server/static/` and is embedded by
`include_dir!`, so build it before the Rust binary. A fresh checkout without
`pnpm build` still compiles and serves the placeholder shell.

## 2. HTTP pipeline smoke test

Use an ephemeral port, a temp data dir, and a throwaway database on the local
Postgres server. Set `WORKBENCH_TEST_POSTGRES_URL` to a database where the
current user can create and drop databases. Never reuse `.workbench`, a fixed
port, or a shared database. Clean up the process, database, and directory even
on failure.

```sh
set -euo pipefail
PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')
DATA=$(mktemp -d "${TMPDIR:-/tmp}/workbench-verify.XXXXXX")
DB=workbench-verify-$$
BASE_DATABASE_URL="${WORKBENCH_TEST_POSTGRES_URL:-postgres://workbench@127.0.0.1:55433/workbench}"
DATABASE_URL=$(python3 - "$BASE_DATABASE_URL" "$DB" <<'PY'
from urllib.parse import urlsplit, urlunsplit
import sys
base, database = sys.argv[1:]
url = urlsplit(base)
print(urlunsplit((url.scheme, url.netloc, "/" + database, url.query, url.fragment)))
PY
)
PID=
EVENTS_PID=
cleanup() {
  if [ -n "$EVENTS_PID" ]; then kill "$EVENTS_PID" 2>/dev/null || true; fi
  if [ -n "$PID" ]; then kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; fi
  dropdb --if-exists --maintenance-db="$BASE_DATABASE_URL" "$DB" >/dev/null 2>&1 || true
  rm -rf "$DATA"
}
trap cleanup EXIT
createdb --maintenance-db="$BASE_DATABASE_URL" "$DB"
cargo build -p workbench-server
WORKBENCH_ADDR=127.0.0.1:$PORT WORKBENCH_DATA_DIR="$DATA" \
WORKBENCH_DATABASE_URL="$DATABASE_URL" \
WORKBENCH_MODEL_BASE_URL="${WORKBENCH_MODEL_BASE_URL:-}" \
WORKBENCH_MODEL="${WORKBENCH_MODEL:-}" \
WORKBENCH_MODEL_API_KEY="${WORKBENCH_MODEL_API_KEY:-}" \
  ./target/debug/workbench serve >"$DATA/server.log" 2>&1 &
PID=$!
for _ in $(seq 1 100); do curl -fsS "http://127.0.0.1:$PORT/api/health" >/dev/null 2>&1 && break; sleep 0.2; done

# Subscribe before mutating so project.created and project.updated are captured.
curl -sS -N --max-time 4 "http://127.0.0.1:$PORT/api/events" >"$DATA/events.sse" 2>/dev/null &
EVENTS_PID=$!
sleep 0.3

ORG=$(curl -sS -X POST "http://127.0.0.1:$PORT/api/orgs" \
  -H 'content-type: application/json' -d '{"name":"Smoke Org"}')
ORG_ID=$(printf '%s' "$ORG" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
ORG_SLUG=$(printf '%s' "$ORG" | python3 -c 'import json,sys; print(json.load(sys.stdin)["slug"])')
PROJECT=$(curl -sS -X POST "http://127.0.0.1:$PORT/api/orgs/$ORG_ID/projects" \
  -H 'content-type: application/json' \
  -d '{"name":"Smoke Test"}')
PROJECT_ID=$(printf '%s' "$PROJECT" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
SLUG=$(printf '%s' "$PROJECT" | python3 -c 'import json,sys; print(json.load(sys.stdin)["slug"])')
# Provisioning creates main; no attempt below may move it.
BARE="$DATA/repos/$ORG_SLUG-$SLUG.git"
MAIN_BEFORE=$(git -C "$BARE" rev-parse refs/heads/main)

# Add approved discovery over HTTP. With no model configured, the server uses
# TemplateSpecWriter and TemplateAgent so this smoke test stays offline.
PERSONA=$(curl -fsS -X POST "http://127.0.0.1:$PORT/api/orgs/$ORG_ID/personas" \
  -H 'content-type: application/json' \
  -d '{"name":"Smoke customer","role":"café owner","goals":["serve customers"],"pains":[],"constraints":[]}')
PERSONA_ID=$(printf '%s' "$PERSONA" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
PERSONA_VERSION=$(printf '%s' "$PERSONA" | python3 -c 'import json,sys; print(json.load(sys.stdin)["version"])')
curl -fsS -X POST "http://127.0.0.1:$PORT/api/projects/$PROJECT_ID/roster" \
  -H 'content-type: application/json' \
  -d "{\"persona_id\":\"$PERSONA_ID\",\"version\":$PERSONA_VERSION}" >/dev/null
STORY=$(curl -fsS -X POST "http://127.0.0.1:$PORT/api/projects/$PROJECT_ID/stories" \
  -H 'content-type: application/json' \
  -d "{\"persona_id\":\"$PERSONA_ID\",\"title\":\"Browse the menu\",\"as_a\":\"café owner\",\"i_want\":\"to publish today's menu\",\"so_that\":\"customers can choose before visiting\",\"acceptance_criteria\":[\"The menu is visible\"],\"priority\":\"must\"}")
printf '%s' "$STORY" | python3 -c 'import json,sys; assert json.load(sys.stdin)["title"] == "Browse the menu"'
REVISION=$(curl -fsS -X POST "http://127.0.0.1:$PORT/api/projects/$PROJECT_ID/discovery/revisions")
DISCOVERY_REVISION=$(printf '%s' "$REVISION" | python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["approved_by"]; print(r["counter"])')

# Before the first deployment the app URL answers a readable 404, for HEAD too.
[ "$(curl -sS -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/apps/$ORG_SLUG/$SLUG/")" = "404" ]
curl -sS "http://127.0.0.1:$PORT/apps/$ORG_SLUG/$SLUG/" | grep -q "No deployment yet"
[ "$(curl -sS -o /dev/null -w '%{http_code}' -I "http://127.0.0.1:$PORT/apps/$ORG_SLUG/$SLUG/")" = "404" ]
curl -sS "http://127.0.0.1:$PORT/apps/$ORG_SLUG/nope/" | grep -q "No such project"
curl -fsS "http://127.0.0.1:$PORT/projects/$SLUG/attempts" | grep -q 'id="root"'

curl -fsS "http://127.0.0.1:$PORT/openapi.json" \
  | python3 -c 'import json,sys; doc=json.load(sys.stdin); assert doc["openapi"].startswith("3.1"); assert "/api/orgs/{org_id}/projects" in doc["paths"]; assert "/api/projects/{id}" in doc["paths"]; print(sorted(doc["paths"]))'

RENAMED=$(curl -sS -X PATCH "http://127.0.0.1:$PORT/api/projects/$PROJECT_ID" \
  -H 'content-type: application/json' -d '{"name":"Smoke Renamed"}')
printf '%s' "$RENAMED" | python3 -c 'import json,sys; p=json.load(sys.stdin); assert p["name"] == "Smoke Renamed" and p["slug"] == sys.argv[1]' "$SLUG"

sleep 0.3
kill "$EVENTS_PID" 2>/dev/null || true
wait "$EVENTS_PID" 2>/dev/null || true
grep -q '^event: resync' "$DATA/events.sse"
grep -q '^event: project.created' "$DATA/events.sse"
grep -q '^event: project.updated' "$DATA/events.sse"
grep -q '^id: ' "$DATA/events.sse"

BOARD=$(curl -fsS "http://127.0.0.1:$PORT/api/projects/$PROJECT_ID/board")
BACKLOG=$(printf '%s' "$BOARD" | python3 -c 'import json,sys; print(json.load(sys.stdin)["stages"][0]["id"])')
PROGRESS=$(printf '%s' "$BOARD" | python3 -c 'import json,sys; print(json.load(sys.stdin)["stages"][1]["id"])')
CARD=$(curl -sS -X POST "http://127.0.0.1:$PORT/api/projects/$PROJECT_ID/work-items" \
  -H 'content-type: application/json' \
  -d "{\"board_stage_id\":\"$BACKLOG\",\"title\":\"Smoke card\",\"description\":\"smoke board page\"}")
CARD_ID=$(printf '%s' "$CARD" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
curl -fsS -X POST "http://127.0.0.1:$PORT/api/projects/$PROJECT_ID/work-items/$CARD_ID/move" \
  -H 'content-type: application/json' -d "{\"board_stage_id\":\"$PROGRESS\"}" >/dev/null

CARD_STAGE=""
for _ in $(seq 1 200); do
  BOARD=$(curl -fsS "http://127.0.0.1:$PORT/api/projects/$PROJECT_ID/board")
  CARD_STAGE=$(printf '%s' "$BOARD" | python3 -c '
import json,sys
board=json.load(sys.stdin)
for stage in board["stages"]:
    if any(item["id"] == sys.argv[1] for item in stage["items"]):
        print(stage["name"]); break
' "$CARD_ID")
  [ "$CARD_STAGE" = "Done" ] && break
  sleep 0.1
done
[ "$CARD_STAGE" = "Done" ]
curl -fsS "http://127.0.0.1:$PORT/api/overview" \
  | python3 -c 'import json,sys; o=json.load(sys.stdin); assert o["projects"][0]["slug"] == sys.argv[1]' "$SLUG"

ATTEMPT=$(curl -sS -X POST "http://127.0.0.1:$PORT/api/projects/$PROJECT_ID/attempts" \
  -H 'content-type: application/json' \
  -d '{"prompt":"smoke test page"}')
ATTEMPT_ID=$(printf '%s' "$ATTEMPT" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
ATTEMPT_REVISION=$(printf '%s' "$ATTEMPT" | python3 -c 'import json,sys; a=json.load(sys.stdin); assert a["stage"] == "queued"; print(a["discovery_revision"])')
[ "$ATTEMPT_REVISION" -gt "$DISCOVERY_REVISION" ]

for _ in $(seq 1 100); do
  STAGE=$(curl -sS "http://127.0.0.1:$PORT/api/attempts/$ATTEMPT_ID" \
    | python3 -c 'import json,sys; print(json.load(sys.stdin)["stage"])')
  case "$STAGE" in
    deployed | failed) break ;;
  esac
  sleep 0.1
done
[ "$STAGE" = "deployed" ]

# Decision inbox smoke. TemplateAgent returns no decisions, so seed the final
# persisted shape into this throwaway database. The shared decision row plus
# two evidence rows represents two same-subject filings; this checks the read
# contract, not Factory's deduplication transaction. Factory dedupe is covered
# by workbench-core tests.
DIRECTION_ID=00000000-0000-4000-8000-000000000101
WORDING_ONE_ID=00000000-0000-4000-8000-000000000102
WORDING_TWO_ID=00000000-0000-4000-8000-000000000103
CODE_FIX_ID=00000000-0000-4000-8000-000000000104
DISCOVERY_ID=00000000-0000-4000-8000-000000000105
MEMBER_TWO=verify-member-two
DIRECTION_KEY=$(python3 -c 'import hashlib; print("question:direction:" + hashlib.sha256(b"direction:question:which menu layout? ".strip().lower()).hexdigest())')
WORDING_ONE_KEY=$(python3 -c 'import hashlib; print("question:wording-drift:" + hashlib.sha256(b"wording-drift:question:use the shorter title?").hexdigest())')
WORDING_TWO_KEY=$(python3 -c 'import hashlib; print("question:wording-drift:" + hashlib.sha256(b"wording-drift:question:keep the original heading?").hexdigest())')
psql "$DATABASE_URL" \
  -v org_id="$ORG_ID" -v project_id="$PROJECT_ID" -v attempt_id="$ATTEMPT_ID" \
  -v direction_id="$DIRECTION_ID" -v wording_one_id="$WORDING_ONE_ID" \
  -v wording_two_id="$WORDING_TWO_ID" -v direction_key="$DIRECTION_KEY" \
  -v wording_one_key="$WORDING_ONE_KEY" -v wording_two_key="$WORDING_TWO_KEY" \
  -v code_fix_id="$CODE_FIX_ID" -v discovery_id="$DISCOVERY_ID" \
  -v member_two="$MEMBER_TWO" <<'SQL'
INSERT INTO memberships (org_id, subject, username, role, created_at)
VALUES (:'org_id', :'member_two', 'verify-member-two', 'member', now());
WITH stage AS (
  SELECT id FROM board_stages WHERE project_id=:'project_id' ORDER BY position LIMIT 1
), items(id, title, question, decision_kind, options, blocking, audience, dedupe_key) AS (
  VALUES
    (:'direction_id'::uuid, 'Menu layout', 'Which menu layout?', 'direction',
     '[{"value":"compact","label":"Compact"},{"value":"spacious","label":"Spacious"}]'::jsonb,
     'blocks-work', 'member', :'direction_key'),
    (:'wording_one_id'::uuid, 'Short title', 'Use the shorter title?', 'wording-drift',
     '[]'::jsonb, 'informational', 'member', :'wording_one_key'),
    (:'wording_two_id'::uuid, 'Original heading', 'Keep the original heading?', 'wording-drift',
     '[]'::jsonb, 'informational', 'member', :'wording_two_key'),
    (:'code_fix_id'::uuid, 'Code fix', 'Restore the expected file?', 'spec-conflict',
     '[]'::jsonb, 'informational', 'member', 'verify-code-fix'),
    (:'discovery_id'::uuid, 'Discovery update', 'Record this customer?', 'spec-mismatch',
     '[]'::jsonb, 'informational', 'member', 'verify-discovery')
)
INSERT INTO work_items
  (id, project_id, board_stage_id, title, kind, position, decision_kind, question,
   options, blocking, audience, answer_state, dedupe_key, created_at, updated_at)
SELECT items.id, :'project_id', stage.id, items.title, 'decision',
       100 + row_number() OVER (), items.decision_kind, items.question,
       items.options, items.blocking, items.audience, 'open', items.dedupe_key, now(), now()
FROM items CROSS JOIN stage;
INSERT INTO decision_evidence (project_id, decision_id, attempt_id, evidence, created_at)
VALUES
  (:'project_id', :'direction_id', :'attempt_id', '[{"source":"verify","detail":"Two layouts were tested."}]', now()),
  (:'project_id', :'wording_one_id', :'attempt_id', '[{"source":"verify","detail":"The generated heading is longer."}]', now()),
  (:'project_id', :'wording_two_id', :'attempt_id', '[{"source":"verify","detail":"The generated heading differs."}]', now()),
  (:'project_id', :'direction_id', :'attempt_id', '[{"source":"verify","detail":"A repeated filing added evidence."}]', now());
INSERT INTO decision_seen (org_id, subject, decision_id, seen_updated_at)
SELECT :'org_id', :'member_two', id, updated_at FROM work_items WHERE id=:'direction_id';
SQL

INBOX_URL="http://127.0.0.1:$PORT/api/orgs/$ORG_ID/decision-inbox"
INBOX=$(curl -fsS "$INBOX_URL")
printf '%s' "$INBOX" | python3 -c 'import json,sys; d=json.load(sys.stdin); xs=[x for g in d["groups"] for x in g["decisions"]]; x=next(x for x in xs if x["id"] == sys.argv[1]); assert x["changed"] and len(x["evidence"]) == 2, x' "$DIRECTION_ID"
curl -fsS "$INBOX_URL" | python3 -c 'import json,sys; d=json.load(sys.stdin); xs=[x for g in d["groups"] for x in g["decisions"]]; assert not next(x for x in xs if x["id"] == sys.argv[1])["changed"]' "$DIRECTION_ID"

# A newer version appears changed through MCP. The following HTTP read must
# still report it changed, proving that MCP did not mark it seen.
psql "$DATABASE_URL" \
  -c "UPDATE work_items SET updated_at=clock_timestamp() WHERE id='$DIRECTION_ID'" >/dev/null
curl -fsS -X POST "http://127.0.0.1:$PORT/mcp" \
  -H 'content-type: application/json' -H 'accept: application/json, text/event-stream' \
  -H 'mcp-protocol-version: 2026-07-28' -H 'mcp-method: tools/call' \
  -H 'mcp-name: get_decision_inbox' \
  -d "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"get_decision_inbox\",\"arguments\":{\"org_id\":\"$ORG_ID\"},\"_meta\":{\"io.modelcontextprotocol/protocolVersion\":\"2026-07-28\",\"io.modelcontextprotocol/clientCapabilities\":{}}}}" \
  | python3 -c 'import json,sys; r=json.load(sys.stdin)["result"]; d=json.loads(r["content"][0]["text"]); xs=[x for g in d["groups"] for x in g["decisions"]]; assert next(x for x in xs if x["id"] == sys.argv[1])["changed"]' "$DIRECTION_ID"
curl -fsS "$INBOX_URL" | python3 -c 'import json,sys; d=json.load(sys.stdin); xs=[x for g in d["groups"] for x in g["decisions"]]; assert next(x for x in xs if x["id"] == sys.argv[1])["changed"]' "$DIRECTION_ID"

curl -fsS -X POST "http://127.0.0.1:$PORT/api/orgs/$ORG_ID/decisions/$DIRECTION_ID/answer" \
  -H 'content-type: application/json' -d '{"answer":"compact","action":"none"}' \
  | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["decision_id"] == sys.argv[1] and d["action"] == "none" and d["produced"] == [{"type":"no_action"}], d' "$DIRECTION_ID"
curl -fsS -X POST "http://127.0.0.1:$PORT/api/orgs/$ORG_ID/decisions/$CODE_FIX_ID/answer" \
  -H 'content-type: application/json' \
  -d '{"answer":"Restore the expected file","action":"code_fix","work_items":[{"title":"Restore file","description":"Add the missing file."}]}' \
  | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["produced"][0]["type"] == "board_item", d'
CLIENT_PERSONA_ID=00000000-0000-4000-8000-000000000199
curl -fsS -X POST "http://127.0.0.1:$PORT/api/orgs/$ORG_ID/decisions/$DISCOVERY_ID/answer" \
  -H 'content-type: application/json' \
  -d "{\"answer\":\"Record this customer\",\"action\":\"discovery_batch\",\"operations\":[{\"type\":\"create_persona\",\"arguments\":{\"id\":\"$CLIENT_PERSONA_ID\",\"name\":\"Verify customer\",\"role\":\"Uses the app\"}}]}" \
  | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["produced"][0]["kind"] == "persona" and d["produced"][0]["id"] != sys.argv[1], d' "$CLIENT_PERSONA_ID"
[ "$(curl -sS -o "$DATA/invalid-answer.json" -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/api/orgs/$ORG_ID/decisions/$DISCOVERY_ID/answer" \
  -H 'content-type: application/json' \
  -d '{"answer":"No action","action":"none","operations":[{"type":"create_persona","arguments":{"name":"Invalid","role":"Invalid"}}]}')" = "400" ]
curl -fsS "$INBOX_URL" \
  | python3 -c 'import json,sys; d=json.load(sys.stdin); assert any(x["id"] == sys.argv[1] for x in d["answered_since_last_look"]), d' "$DIRECTION_ID"
python3 - "$DATA" "$DATABASE_URL" "$MEMBER_TWO" "$ORG_ID" "$DIRECTION_ID" <<'PY'
import json
import os
import subprocess
import sys

data, database_url, subject, org_id, decision_id = sys.argv[1:]
env = dict(os.environ, WORKBENCH_DATA_DIR=data,
           WORKBENCH_DATABASE_URL=database_url,
           WORKBENCH_STDIO_SUBJECT=subject)
process = subprocess.Popen(["./target/debug/workbench", "mcp"], stdin=subprocess.PIPE,
                           stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                           text=True, env=env)
meta = {"io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "verify-member", "version": "0"},
        "io.modelcontextprotocol/clientCapabilities": {}}
process.stdin.write(json.dumps({"jsonrpc": "2.0", "id": 1,
                                "method": "server/discover",
                                "params": {"_meta": meta}}) + "\n")
process.stdin.flush()
discover = json.loads(process.stdout.readline())
assert discover["result"]["supportedVersions"] == ["2026-07-28"], discover
for request_id in (2, 3):
    request = {"jsonrpc": "2.0", "id": request_id, "method": "tools/call",
               "params": {"name": "get_decision_inbox",
                          "arguments": {"org_id": org_id}, "_meta": meta}}
    process.stdin.write(json.dumps(request) + "\n")
    process.stdin.flush()
    response = json.loads(process.stdout.readline())
    result = response["result"]
    assert not result.get("isError"), result
    inbox = json.loads(result["content"][0]["text"])
    assert any(item["id"] == decision_id
               for item in inbox["answered_since_last_look"]), inbox
process.stdin.close()
process.wait(timeout=10)
PY
curl -fsS "http://127.0.0.1:$PORT/api/orgs/$ORG_ID/decisions/$DIRECTION_ID/history" \
  | python3 -c 'import json,sys; h=json.load(sys.stdin); assert h["decision"]["answer"] == "compact" and len(h["events"]) == 1 and h["events"][0]["produced"] == [{"type":"no_action"}], h'
curl -fsS -X POST "http://127.0.0.1:$PORT/api/orgs/$ORG_ID/decision-answers" \
  -H 'content-type: application/json' \
  -d "{\"decision_ids\":[\"$WORDING_ONE_ID\",\"$WORDING_TWO_ID\"],\"kind\":\"wording-drift\"}" \
  | python3 -c 'import json,sys; events=json.load(sys.stdin); assert len(events) == 2, events'

# The attempt pushed attempt/<id> with the artifact and did not move main.
[ "$(git -C "$BARE" rev-parse refs/heads/main)" = "$MAIN_BEFORE" ]
git -C "$BARE" show-ref --verify --quiet "refs/heads/attempt/$ATTEMPT_ID"
! git -C "$BARE" for-each-ref --format='%(refname)' | grep -v -e '^refs/heads/main$' -e '^refs/heads/attempt/'
git -C "$BARE" show "attempt/$ATTEMPT_ID:index.html" | grep -q "smoke test page"
git -C "$BARE" show "attempt/$ATTEMPT_ID:SPEC.md" \
  | python3 -c 'import sys; spec=sys.stdin.read(); assert "## Product intent" in spec; assert "Revision: " + sys.argv[1] in spec; assert "Smoke customer" in spec; assert "Browse the menu" in spec; assert spec.count("## Product intent") == 1; assert spec.index("## Product intent") < spec.index("\n## Requirements\n")' "$ATTEMPT_REVISION"
ATTEMPT_RESULT=$(curl -fsS "http://127.0.0.1:$PORT/api/attempts/$ATTEMPT_ID")
printf '%s' "$ATTEMPT_RESULT" | python3 -c 'import json,sys; a=json.load(sys.stdin); assert a["stage"] == "deployed" and a["discovery_revision"] == int(sys.argv[1]), a' "$ATTEMPT_REVISION"

THREAD=$(curl -sS -X POST "http://127.0.0.1:$PORT/api/threads" \
  -H 'content-type: application/json' \
  -d "{\"title\":\"Workspace smoke\",\"project_id\":\"$PROJECT_ID\"}")
THREAD_ID=$(printf '%s' "$THREAD" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
WORKSPACE=$(curl -sS -X POST "http://127.0.0.1:$PORT/api/workspaces" \
  -H 'content-type: application/json' -d "{\"thread_id\":\"$THREAD_ID\"}")
WORKSPACE_ID=$(printf '%s' "$WORKSPACE" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
# Workspaces check out main, which stays empty until a person merges an attempt.
curl -fsS "http://127.0.0.1:$PORT/api/workspaces/$WORKSPACE_ID/files" \
  | python3 -c 'import json,sys; names=[e["path"] for e in json.load(sys.stdin)["entries"]]; assert names == [], names'
curl -fsS -X PUT "http://127.0.0.1:$PORT/api/workspaces/$WORKSPACE_ID/file" \
  -H 'content-type: application/json' \
  -d '{"path":"src/smoke.txt","content":"workspace smoke\n"}' >/dev/null
curl -fsS "http://127.0.0.1:$PORT/api/workspaces/$WORKSPACE_ID/file?path=src/smoke.txt" \
  | python3 -c 'import json,sys; assert json.load(sys.stdin)["content"] == "workspace smoke\n"'
curl -fsS "http://127.0.0.1:$PORT/api/workspaces/$WORKSPACE_ID/diff" \
  | python3 -c 'import json,sys; assert any("smoke.txt" in line for line in json.load(sys.stdin)["status"])'
curl -fsS -X POST "http://127.0.0.1:$PORT/api/workspaces/$WORKSPACE_ID/checks" \
  -H 'content-type: application/json' -d '{"check":"fmt"}' \
  | python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["check"] == "fmt" and not r["timed_out"], r'
# Publishing needs a configured forge; the integration contract test covers it
# with a fake adapter. Do not publish against the local adapter.
curl -fsS -X DELETE "http://127.0.0.1:$PORT/api/workspaces/$WORKSPACE_ID" \
  | python3 -c 'import json,sys; assert json.load(sys.stdin)["status"] == "closed"'

# Threads are durable and scoped to their project.
SCOPED=$(curl -sS -X POST "http://127.0.0.1:$PORT/api/threads" \
  -H 'content-type: application/json' \
  -d "{\"title\":\"Thread smoke\",\"project_id\":\"$PROJECT_ID\"}")
SCOPED_ID=$(printf '%s' "$SCOPED" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
curl -fsS "http://127.0.0.1:$PORT/api/threads?project_id=$PROJECT_ID" \
  | python3 -c 'import json,sys; ids=[t["id"] for t in json.load(sys.stdin)]; assert sys.argv[1] in ids, ids' "$SCOPED_ID"
curl -fsS -X PATCH "http://127.0.0.1:$PORT/api/threads/$SCOPED_ID" \
  -H 'content-type: application/json' -d '{"title":"Thread renamed"}' >/dev/null
curl -fsS "http://127.0.0.1:$PORT/api/threads/$SCOPED_ID" \
  | python3 -c 'import json,sys; t=json.load(sys.stdin); assert t["title"] == "Thread renamed" and t["messages"] == [], t'
curl -fsS -X DELETE "http://127.0.0.1:$PORT/api/threads/$SCOPED_ID" >/dev/null
[ "$(curl -sS -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/api/threads/$SCOPED_ID")" = "404" ]

curl -fsS "http://127.0.0.1:$PORT/apps/$ORG_SLUG/$SLUG/" | grep -q "smoke test page"
[ "$(curl -sS -o /dev/null -w '%{http_code}' -I "http://127.0.0.1:$PORT/apps/$ORG_SLUG/$SLUG/")" = "200" ]
curl -fsS "http://127.0.0.1:$PORT/projects/$SLUG/attempts/$ATTEMPT_ID" | grep -q 'id="root"'
curl -fsS "http://127.0.0.1:$PORT/api/health"
curl -fsS "http://127.0.0.1:$PORT/" | grep -q 'id="root"'

curl -fsS -X POST "http://127.0.0.1:$PORT/mcp" \
  -H 'content-type: application/json' \
  -H 'accept: application/json, text/event-stream' \
  -H 'mcp-protocol-version: 2026-07-28' \
  -H 'mcp-method: tools/list' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}' \
  | python3 -c 'import json,sys; names=sorted(t["name"] for t in json.load(sys.stdin)["result"]["tools"]); assert len(names) == 66, names; print(names)'

curl -fsS -X POST "http://127.0.0.1:$PORT/mcp" \
  -H 'content-type: application/json' \
  -H 'accept: application/json, text/event-stream' \
  -H 'mcp-protocol-version: 2026-07-28' \
  -H 'mcp-method: resources/read' \
  -H "mcp-name: workbench://orgs/$ORG_ID/projects/$SLUG" \
  -d "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"resources/read\",\"params\":{\"uri\":\"workbench://orgs/$ORG_ID/projects/$SLUG\",\"_meta\":{\"io.modelcontextprotocol/protocolVersion\":\"2026-07-28\",\"io.modelcontextprotocol/clientCapabilities\":{}}}}" \
  | python3 -c 'import json,sys; text=json.load(sys.stdin)["result"]["contents"][0]["text"]; assert json.loads(text)["slug"] == sys.argv[1]' "$SLUG"

curl -fsS -X POST "http://127.0.0.1:$PORT/mcp" \
  -H 'content-type: application/json' \
  -H 'accept: application/json, text/event-stream' \
  -H 'mcp-protocol-version: 2026-07-28' \
  -H 'mcp-method: prompts/list' \
  -d '{"jsonrpc":"2.0","id":3,"method":"prompts/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}' \
  | python3 -c 'import json,sys; names=[p["name"] for p in json.load(sys.stdin)["result"]["prompts"]]; assert "ship_feature" in names, names'

# Revision 2026-07-28 has no `initialize`: it is method-not-found, not a version error.
[ "$(curl -sS -o "$DATA/initialize.json" -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/mcp" \
  -H 'content-type: application/json' \
  -H 'accept: application/json, text/event-stream' \
  -H 'mcp-protocol-version: 2026-07-28' \
  -H 'mcp-method: initialize' \
  -d '{"jsonrpc":"2.0","id":4,"method":"initialize","params":{"protocolVersion":"2026-07-28","capabilities":{},"clientInfo":{"name":"verify","version":"0"},"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"verify","version":"0"},"io.modelcontextprotocol/clientCapabilities":{}}}}')" = "404" ]
python3 -c 'import json,sys; e=json.load(open(sys.argv[1]))["error"]; assert e == {"code": -32601, "message": "initialize", "data": {"supported": ["2026-07-28"]}}, e' "$DATA/initialize.json"

curl -fsS "http://127.0.0.1:$PORT/mcp/server-card" \
  | python3 -c 'import json,sys; card=json.load(sys.stdin); assert card["remotes"][0]["supportedProtocolVersions"] == ["2026-07-28"], card'

DELETED=$(curl -sS -X DELETE "http://127.0.0.1:$PORT/api/projects/$PROJECT_ID")
printf '%s' "$DELETED" | python3 -c 'import json,sys; assert json.load(sys.stdin)["deleted_at"]'
[ "$(curl -sS -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/apps/$ORG_SLUG/$SLUG/")" = "404" ]

if [ -n "${WORKBENCH_MODEL_API_KEY:-}" ]; then
  CHAT_THREAD=$(curl -sS -X POST "http://127.0.0.1:$PORT/api/threads" \
    -H 'content-type: application/json' -d '{"title":"Chat smoke"}')
  CHAT_THREAD_ID=$(printf '%s' "$CHAT_THREAD" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
  curl -sS -N --max-time 120 "http://127.0.0.1:$PORT/api/chat" \
    -H 'content-type: application/json' \
    -d "{\"thread_id\":\"$CHAT_THREAD_ID\",\"messages\":[{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"Say hello in one short sentence.\"}]}]}" \
    >"$DATA/chat.sse"
  grep -q 'data: \[DONE\]' "$DATA/chat.sse"
  grep -q '"content"' "$DATA/chat.sse"
else
  CHAT_THREAD=$(curl -sS -X POST "http://127.0.0.1:$PORT/api/threads" \
    -H 'content-type: application/json' -d '{"title":"Chat smoke"}')
  CHAT_THREAD_ID=$(printf '%s' "$CHAT_THREAD" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
  STATUS=$(curl -sS -o /dev/null -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/api/chat" \
    -H 'content-type: application/json' \
    -d "{\"thread_id\":\"$CHAT_THREAD_ID\",\"messages\":[{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"hello\"}]}]}")
  [ "$STATUS" = "503" ]
fi
```

`/api/health` must report `status: ok` with one project and two attempts. `main` is created when
the project is provisioned; the attempt must leave it at the same commit and
push only `attempt/<id>`, which carries the generated files.
`GET /apps/<org-slug>/<project-slug>/` must serve the generated page. `/` must serve the
built console shell. `GET /openapi.json` must return an OpenAPI 3.1 document.
`POST /mcp` must answer `server/discover`, expose the same 66 tools, and read a project resource, and `/api/chat` must stream `[DONE]`
with a model configured or return `503` without one.

## 3. Workflow gates smoke test

This test uses a throwaway local Postgres database, data directory, and port. It
enables the `spec` gate through the policy API, checks its MCP read, and answers
two inbox decisions. The first attempt must deploy after `proceed`; the second
must fail after `stop`.

```sh
set -euo pipefail
PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')
DATA=$(mktemp -d "${TMPDIR:-/tmp}/workbench-gates.XXXXXX")
DB=workbench-gates-$$
BASE_DATABASE_URL="${WORKBENCH_TEST_POSTGRES_URL:-postgres://workbench@127.0.0.1:55433/workbench}"
DATABASE_URL=$(python3 - "$BASE_DATABASE_URL" "$DB" <<'PY'
from urllib.parse import urlsplit, urlunsplit
import sys
base, database = sys.argv[1:]
url = urlsplit(base)
print(urlunsplit((url.scheme, url.netloc, "/" + database, url.query, url.fragment)))
PY
)
PID=
cleanup() {
  if [ -n "$PID" ]; then kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; fi
  dropdb --if-exists --maintenance-db="$BASE_DATABASE_URL" "$DB" >/dev/null 2>&1 || true
  rm -rf "$DATA"
}
trap cleanup EXIT
createdb --maintenance-db="$BASE_DATABASE_URL" "$DB"
cargo build -p workbench-server
WORKBENCH_ADDR=127.0.0.1:$PORT WORKBENCH_DATA_DIR="$DATA" \
WORKBENCH_DATABASE_URL="$DATABASE_URL" \
WORKBENCH_MODEL_BASE_URL="${WORKBENCH_MODEL_BASE_URL:-}" \
WORKBENCH_MODEL="${WORKBENCH_MODEL:-}" \
WORKBENCH_MODEL_API_KEY="${WORKBENCH_MODEL_API_KEY:-}" \
  ./target/debug/workbench serve >"$DATA/server.log" 2>&1 &
PID=$!
READY=
for _ in $(seq 1 100); do
  if curl -fsS "http://127.0.0.1:$PORT/api/health" >/dev/null 2>&1; then READY=1; break; fi
  sleep 0.1
done
[ "$READY" = 1 ] || { cat "$DATA/server.log"; exit 1; }
BASE="http://127.0.0.1:$PORT"

ORG=$(curl -fsS -X POST "$BASE/api/orgs" -H 'content-type: application/json' \
  -d '{"name":"Gate Smoke Org"}')
ORG_ID=$(printf '%s' "$ORG" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
curl -fsS -X PATCH "$BASE/api/orgs/$ORG_ID/workflow-policy" \
  -H 'content-type: application/json' \
  -d '{"spec":{"enabled":true,"locked":false}}' \
  | python3 -c 'import json,sys; assert json.load(sys.stdin)["spec"]["enabled"]'
PROJECT=$(curl -fsS -X POST "$BASE/api/orgs/$ORG_ID/projects" \
  -H 'content-type: application/json' -d '{"name":"Gate Smoke"}')
PROJECT_ID=$(printf '%s' "$PROJECT" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')

# The MCP HTTP transport requires mcp-name for tools/call.
curl -fsS -X POST "$BASE/mcp" \
  -H 'content-type: application/json' -H 'accept: application/json, text/event-stream' \
  -H 'mcp-protocol-version: 2026-07-28' -H 'mcp-method: tools/call' \
  -H 'mcp-name: get_workflow_gates' \
  -d "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"get_workflow_gates\",\"arguments\":{\"project_id\":\"$PROJECT_ID\"},\"_meta\":{\"io.modelcontextprotocol/protocolVersion\":\"2026-07-28\",\"io.modelcontextprotocol/clientCapabilities\":{}}}}" \
  | python3 -c 'import json,sys; r=json.load(sys.stdin)["result"]; d=json.loads(r["content"][0]["text"]); assert d["spec"]["enabled"] and d["spec"]["org_enabled"], d'

run_gate_attempt() {
  verdict=$1
  prompt=$2
  attempt=$(curl -fsS -X POST "$BASE/api/projects/$PROJECT_ID/attempts" \
    -H 'content-type: application/json' -d "{\"prompt\":\"$prompt\"}")
  attempt_id=$(printf '%s' "$attempt" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
  stage=
  for _ in $(seq 1 200); do
    stage=$(curl -fsS "$BASE/api/attempts/$attempt_id" \
      | python3 -c 'import json,sys; print(json.load(sys.stdin)["stage"])')
    [ "$stage" = awaiting_spec ] && break
    sleep 0.1
  done
  [ "$stage" = awaiting_spec ]
  inbox=$(curl -fsS "$BASE/api/orgs/$ORG_ID/decision-inbox")
  decision_id=$(printf '%s' "$inbox" | python3 -c '
import json,sys
d=json.load(sys.stdin)
xs=[x for group in d["groups"] for x in group["decisions"]]
x=next(x for x in xs if sys.argv[1] in x["source_attempt_ids"] and "spec workflow gate" in x["question"])
assert x["audience"] == "member" and x["answer_state"] == "open", x
assert {o["value"] for o in x["options"]} == {"proceed", "stop"}, x
print(x["id"])
' "$attempt_id")
  curl -fsS -X POST "$BASE/api/orgs/$ORG_ID/decisions/$decision_id/answer" \
    -H 'content-type: application/json' -d "{\"answer\":\"$verdict\"}" \
    | python3 -c 'import json,sys; assert json.load(sys.stdin)["answer"] == sys.argv[1]' "$verdict"
  stage=
  for _ in $(seq 1 300); do
    stage=$(curl -fsS "$BASE/api/attempts/$attempt_id" \
      | python3 -c 'import json,sys; print(json.load(sys.stdin)["stage"])')
    case "$stage" in deployed|failed) break ;; esac
    sleep 0.1
  done
  if [ "$verdict" = proceed ]; then [ "$stage" = deployed ]; else [ "$stage" = failed ]; fi
}

run_gate_attempt proceed 'gate proceed smoke'
run_gate_attempt stop 'gate stop smoke'
```

## 4. Auth smoke test

No live identity provider is needed: startup does not contact the issuer, so
this exercises the middleware, stored-token lookup, and public routes.

```sh
set -euo pipefail
PORT=18788
DATA=$(mktemp -d "${TMPDIR:-/tmp}/workbench-auth.XXXXXX")
DB=workbench-auth-$$
docker run -d --name "$DB" -p 127.0.0.1::5432 \
  -e POSTGRES_USER=workbench -e POSTGRES_PASSWORD=workbench \
  -e POSTGRES_DB=workbench postgres:17-alpine >/dev/null
DB_PORT=$(docker port "$DB" 5432/tcp | head -1 | sed 's/.*://')
for _ in $(seq 1 60); do
  docker exec "$DB" psql -U workbench -d workbench -c 'SELECT 1' >/dev/null 2>&1 && break
  sleep 0.5
done
cargo build -p workbench-server
WORKBENCH_ADDR=127.0.0.1:$PORT \
WORKBENCH_DATA_DIR="$DATA" \
WORKBENCH_DATABASE_URL="postgres://workbench:workbench@127.0.0.1:$DB_PORT/workbench" \
WORKBENCH_AUTH=oidc \
WORKBENCH_AUTH_ISSUER=http://127.0.0.1:1/oauth2/openid/workbench \
WORKBENCH_AUTH_CLIENT_ID=workbench \
WORKBENCH_AUTH_CLIENT_SECRET=smoke-secret \
WORKBENCH_AUTH_REDIRECT_URL=http://127.0.0.1:$PORT/auth/callback \
WORKBENCH_AUTH_COOKIE_SECURE=false \
  ./target/debug/workbench serve >"$DATA/server.log" 2>&1 &
PID=$!
trap 'kill $PID 2>/dev/null || true; docker rm -f "$DB" >/dev/null 2>&1 || true; rm -rf "$DATA"' EXIT
for _ in $(seq 1 100); do curl -fsS "http://127.0.0.1:$PORT/api/health" >/dev/null 2>&1 && break; sleep 0.1; done

# Seed one stored token after startup creates the schema. Only the digest is stored.
TOKEN_HASH=$(python3 -c 'import hashlib; print(hashlib.sha256(b"smoke-token").hexdigest())')
docker exec -i "$DB" psql -U workbench -d workbench -v token_hash="$TOKEN_HASH" <<'SQL'
INSERT INTO api_tokens (id, subject, username, name, token_hash, created_at)
VALUES ('00000000-0000-4000-8000-000000000001', 'ci', 'ci', 'ci', :'token_hash', now());
SQL

# Public health, protected API, protected console.
[ "$(curl -sS -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/api/health")" = "200" ]
[ "$(curl -sS -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/api/orgs")" = "401" ]
[ "$(curl -sS -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/")" = "302" ]

[ "$(curl -sS -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT/.well-known/oauth-protected-resource")" = "404" ]
[ "$(curl -sS -o /dev/null -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/otlp/v1/traces")" = "401" ]

# A stored bearer token works for the API, MCP, and identity endpoint.
curl -fsS -H 'authorization: Bearer smoke-token' "http://127.0.0.1:$PORT/api/orgs"
curl -fsS -H 'authorization: Bearer smoke-token' \
  -X POST "http://127.0.0.1:$PORT/mcp" \
  -H 'content-type: application/json' -H 'accept: application/json, text/event-stream' \
  -H 'mcp-protocol-version: 2026-07-28' -H 'mcp-method: tools/list' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}}' \
  | python3 -c 'import json,sys; assert len(json.load(sys.stdin)["result"]["tools"]) == 66'
curl -fsS -H 'authorization: Bearer smoke-token' "http://127.0.0.1:$PORT/auth/me" \
  | python3 -c 'import json,sys; me=json.load(sys.stdin); assert me["authenticated"] and me["username"] == "ci"'

# PWA install files are public and revalidate; hashed assets stay protected
# and are immutable once authenticated. Needs the UI build from step 1.
for path in /manifest.webmanifest /sw.js /icons/icon-192.png; do
  curl -fsS -D - -o /dev/null "http://127.0.0.1:$PORT$path" \
    | grep -qi '^cache-control: no-cache'
done
grep -q 'PREFIX + "[0-9a-f]\{16\}"' crates/workbench-server/static/sw.js
ASSET=$(grep -o '/assets/index-[^"]*\.js' crates/workbench-server/static/index.html | head -1)
[ "$(curl -sS -o /dev/null -w '%{http_code}' "http://127.0.0.1:$PORT$ASSET")" = "302" ]
curl -fsS -H 'authorization: Bearer smoke-token' -D - -o /dev/null "http://127.0.0.1:$PORT$ASSET" \
  | grep -qi '^cache-control: private, max-age=31536000, immutable'
```

## 5. MCP smoke test

```sh
set -euo pipefail
DB=workbench-mcp-$$
SEED_DATA=$(mktemp -d "${TMPDIR:-/tmp}/workbench-mcp-seed.XXXXXX")
MCP_DATA=$(mktemp -d "${TMPDIR:-/tmp}/workbench-mcp.XXXXXX")
docker run -d --name "$DB" -p 127.0.0.1::5432 \
  -e POSTGRES_USER=workbench -e POSTGRES_PASSWORD=workbench \
  -e POSTGRES_DB=workbench postgres:17-alpine >/dev/null
DB_PORT=$(docker port "$DB" 5432/tcp | head -1 | sed 's/.*://')
DATABASE_URL="postgres://workbench:workbench@127.0.0.1:$DB_PORT/workbench"
SEED_PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()')
trap 'kill "${SEED_PID:-}" 2>/dev/null || true; docker rm -f "$DB" >/dev/null 2>&1 || true; rm -rf "$SEED_DATA" "$MCP_DATA"' EXIT
for _ in $(seq 1 60); do
  docker exec "$DB" psql -U workbench -d workbench -c 'SELECT 1' >/dev/null 2>&1 && break
  sleep 0.5
done
WORKBENCH_ADDR=127.0.0.1:$SEED_PORT \
WORKBENCH_DATA_DIR="$SEED_DATA" \
WORKBENCH_DATABASE_URL="$DATABASE_URL" \
  ./target/debug/workbench serve >"$SEED_DATA/server.log" 2>&1 &
SEED_PID=$!
SEED_READY=
for _ in $(seq 1 100); do
  if curl -fsS "http://127.0.0.1:$SEED_PORT/api/health" >/dev/null 2>&1; then SEED_READY=1; break; fi
  sleep 0.1
done
[ "$SEED_READY" = 1 ] || { cat "$SEED_DATA/server.log"; exit 1; }
docker exec -i "$DB" psql -U workbench -d workbench <<'SQL'
INSERT INTO orgs (id, slug, name, created_by, created_at, updated_at)
VALUES ('00000000-0000-4000-8000-000000000002', 'verify-org', 'Verify Org', 'verify', now(), now());
INSERT INTO memberships (org_id, subject, username, role, created_at)
VALUES ('00000000-0000-4000-8000-000000000002', 'verify', 'verify', 'owner', now());
SQL
kill "$SEED_PID" 2>/dev/null || true
wait "$SEED_PID" 2>/dev/null || true
SEED_PID=
python3 - "$MCP_DATA" "$DATABASE_URL" <<'PY'
import hashlib
import json
import os
import subprocess
import sys

env = dict(os.environ, WORKBENCH_DATA_DIR=sys.argv[1],
           WORKBENCH_DATABASE_URL=sys.argv[2],
           WORKBENCH_STDIO_SUBJECT="verify")
process = subprocess.Popen(
    ["./target/debug/workbench", "mcp"],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    stderr=subprocess.DEVNULL,
    text=True,
    env=env,
)
next_id = 0


META = {
    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
    "io.modelcontextprotocol/clientInfo": {"name": "verify", "version": "0"},
    "io.modelcontextprotocol/clientCapabilities": {},
}


def call(method, params=None):
    global next_id
    next_id += 1
    params = dict(params or {})
    params.setdefault("_meta", META)
    process.stdin.write(
        json.dumps({"jsonrpc": "2.0", "id": next_id, "method": method, "params": params}) + "\n"
    )
    process.stdin.flush()
    return json.loads(process.stdout.readline())


def tool(name, arguments):
    result = call("tools/call", {"name": name, "arguments": arguments})["result"]
    assert not result.get("isError"), result
    return json.loads(result["content"][0]["text"])


discover = call("server/discover")["result"]
assert discover["supportedVersions"] == ["2026-07-28"], discover
assert discover["_meta"]["io.modelcontextprotocol/serverInfo"]["name"] == "workbench"
assert discover["capabilities"]["extensions"]["io.modelcontextprotocol/skills"] == {"directoryRead": True}, discover
assert "skill://workbench-factory/SKILL.md" in discover["instructions"], discover
legacy = call("initialize", {
    "protocolVersion": "2026-07-28",
    "capabilities": {},
    "clientInfo": {"name": "verify", "version": "0"},
})["error"]
assert legacy["code"] == -32601 and legacy["data"] == {"supported": ["2026-07-28"]}, legacy
names = sorted(item["name"] for item in call("tools/list")["result"]["tools"])
EXPECTED_TOOLS = [
    "get_health", "create_org", "list_orgs", "get_org", "update_org",
    "delete_org", "list_members", "update_member", "remove_member",
    "create_project", "list_projects", "get_project",
    "update_project", "delete_project", "submit_attempt", "list_attempts",
    "get_attempt", "get_overview", "get_board", "get_discovery", "create_stage",
    "update_stage", "delete_stage", "create_work_item", "get_work_item",
    "update_work_item", "move_work_item", "delete_work_item", "start_work_item",
    "list_deliveries", "get_delivery", "list_agents", "create_agent",
    "get_agent", "update_agent", "delete_agent", "list_skills",
    "create_skill", "get_skill", "read_skill_file", "update_skill",
    "delete_skill", "list_triggers", "create_trigger", "get_trigger",
    "update_trigger", "delete_trigger", "list_runs", "get_run",
    "open_workspace", "close_workspace", "list_workspace_files", "read_workspace_file",
    "write_workspace_file", "delete_workspace_file", "get_workspace_diff", "run_workspace_check",
    "publish_workspace", "search_personas", "wait_for_attempt", "write_discovery",
    "get_decision_inbox", "get_decision_history", "get_workflow_gates",
    "read_customer_sheet", "get_customer_intake",
]
assert names == sorted(EXPECTED_TOOLS), names

org = tool("create_org", {"name": "MCP Smoke Org"})
project = tool("create_project", {"org_id": org["id"], "name": "MCP Smoke"})
assert project["url"] == f"/apps/{org['slug']}/mcp-smoke/", project
attempt = tool("submit_attempt", {"project_id": project["id"], "prompt": "mcp smoke"})
assert attempt["stage"] == "queued", attempt
assert tool("get_project", {"id": project["id"]})["slug"] == "mcp-smoke"
assert tool("get_project", {"org_id": org["id"], "slug": "mcp-smoke"})["id"] == project["id"]
assert [a["id"] for a in tool("list_attempts", {"id": project["id"]})] == [attempt["id"]]
assert tool("get_attempt", {"id": attempt["id"]})["project_id"] == project["id"]
assert tool("list_projects", {"org_id": org["id"]})[0]["id"] == project["id"]
renamed = tool("update_project", {"id": project["id"], "name": "MCP Renamed"})
assert renamed["name"] == "MCP Renamed" and renamed["slug"] == "mcp-smoke"
health = tool("get_health", {})
assert health["status"] == "ok" and health["projects"] == 1, health
waited = tool("wait_for_attempt", {"id": attempt["id"], "timeout_ms": 5000})
assert waited["id"] == attempt["id"], waited
deleted = tool("delete_project", {"id": project["id"]})
assert deleted["deleted_at"], deleted
assert tool("list_projects", {"org_id": org["id"]}) == []

skills = call("skills/list")["result"]["skills"]
assert skills[0]["uri"] == "skill://workbench-factory/SKILL.md", skills
assert [s["frontmatter"]["name"] for s in skills[:6]] == [
    "workbench-factory", "changing-code", "diagnosing-failures",
    "event-agents", "shipping-attempts", "working-the-board",
], skills
fetched = call("skills/get", {"uri": "skill://workbench-factory/SKILL.md"})["result"]["skill"]
assert fetched == skills[0], fetched
for file in fetched["resources"]:
    read = call("resources/read", {"uri": file["uri"]})["result"]["contents"][0]
    data = read["text"].encode()
    assert len(data) == file["size"], file
    assert "sha256:" + hashlib.sha256(data).hexdigest() == file["digest"], file
listing = call("resources/directory/read", {"uri": "skill://workbench-factory/"})["result"]["resources"]
assert any(r["uri"] == "skill://workbench-factory/references/" and r["mimeType"] == "inode/directory" for r in listing), listing
assert call("skills/get", {"uri": "skill://missing/SKILL.md"})["error"]["code"] == -32602

process.stdin.close()
process.wait(timeout=10)
print("MCP OK")
PY
```

Expect `initialize` to answer `-32601` naming `2026-07-28` (HTTP `404` with
`_meta`), discovery to report `2026-07-28`, the Skills extension with directory
reads, instructions that name `skill://workbench-factory/SKILL.md`, and 66
tools. Expect a project with a repository URL and slug URL, a rename that keeps
the slug, a health snapshot, a queued attempt that `wait_for_attempt` can
settle, and a delete that empties the list. `skills/list` must start with
`workbench-factory`; every file in its manifest must read back with the listed
size and `sha256:` digest, the skill directory must list `references/` as
`inode/directory`, and an unknown skill must be `-32602`. MCP stdout must
contain only JSON-RPC lines; the driver reads one line per request.

## 6. Container smoke test (requires Docker)

```sh
set -euo pipefail
IMAGE=workbench:verify
docker build -t "$IMAGE" .
docker run --rm --entrypoint git "$IMAGE" --version
NETWORK=workbench-verify-$$
DB=workbench-verify-db-$$
docker network create "$NETWORK" >/dev/null
docker run -d --rm --name "$DB" --network "$NETWORK" --network-alias postgres \
  -e POSTGRES_USER=workbench -e POSTGRES_PASSWORD=workbench \
  -e POSTGRES_DB=workbench postgres:17-alpine >/dev/null
for _ in $(seq 1 60); do
  docker exec "$DB" psql -U workbench -d workbench -c 'SELECT 1' >/dev/null 2>&1 && break
  sleep 0.5
done
docker run -d --rm --name workbench-verify --network "$NETWORK" \
  -p 18789:8787 -e WORKBENCH_DATA_DIR=/data \
  -e WORKBENCH_DATABASE_URL=postgres://workbench:workbench@postgres:5432/workbench "$IMAGE"
trap 'docker rm -f workbench-verify "$DB" >/dev/null 2>&1 || true; docker network rm "$NETWORK" >/dev/null 2>&1 || true' EXIT
for _ in $(seq 1 30); do
  [ "$(docker inspect -f '{{.State.Health.Status}}' workbench-verify)" = healthy ] && break
  sleep 1
done
curl -fsS http://127.0.0.1:18789/api/health
curl -fsS http://127.0.0.1:18789/ | grep -q 'id="root"'
```

The image must include `git` (the repository adapter shells out to it), report
healthy, serve `/api/health`, and serve the built console shell. Create a
project and submit an attempt as in step 2; the local bare-repository adapter
needs no Forgejo variables.

## 7. Deployment script

`python3 scripts/test_deploy_truenas.py` (step 1) covers the hive MCP deploy
contract with a mock: initialize and session header, authorization, `apps`
lookup, `app_pull_images` plus job polling for an existing app, the structured
`app.create` payload for a missing app, tool-error handling, and argument
validation. A live deploy needs `TRUENAS_API_KEY` and network access to
`https://hive-mcp.58lab.org/mcp`; see `docs/deployment.md`. Do not run a live
deploy as part of routine checks.

## 8. Webhook smoke test

Starts a throwaway Postgres container and server, signs a GitHub delivery, and
checks storage, retry idempotency, a tampered signature, and trigger dispatch
without a model.

```sh
set -euo pipefail
PORT=18791
DATA=$(mktemp -d "${TMPDIR:-/tmp}/workbench-webhooks.XXXXXX")
DB=workbench-webhooks-$$
docker run -d --name "$DB" -p 127.0.0.1::5432 \
  -e POSTGRES_USER=workbench -e POSTGRES_PASSWORD=workbench \
  -e POSTGRES_DB=workbench postgres:17-alpine >/dev/null
DB_PORT=$(docker port "$DB" 5432/tcp | head -1 | sed 's/.*://')
for _ in $(seq 1 60); do
  docker exec "$DB" psql -U workbench -d workbench -c 'SELECT 1' >/dev/null 2>&1 && break
  sleep 0.5
done
WORKBENCH_ADDR=127.0.0.1:$PORT WORKBENCH_DATA_DIR="$DATA" \
WORKBENCH_DATABASE_URL="postgres://workbench:workbench@127.0.0.1:$DB_PORT/workbench" \
WORKBENCH_GITHUB_WEBHOOK_SECRET=hook-secret WORKBENCH_GITHUB_OWNER=acme \
WORKBENCH_GITHUB_TOKEN=fake-token \
  ./target/debug/workbench serve >"$DATA/server.log" 2>&1 &
PID=$!
trap 'kill $PID 2>/dev/null || true; docker rm -f "$DB" >/dev/null 2>&1 || true; rm -rf "$DATA"' EXIT
for _ in $(seq 1 30); do curl -fsS "http://127.0.0.1:$PORT/api/health" >/dev/null 2>&1 && break; sleep 0.1; done

python3 - "$PORT" <<'PY'
import hashlib
import hmac
import json
import sys
import urllib.error
import urllib.request

base = f"http://127.0.0.1:{sys.argv[1]}"
payload = json.dumps({
    "action": "opened",
    "number": 7,
    "pull_request": {
        "number": 7,
        "title": "Add search",
        "html_url": "https://github.com/acme/widgets/pull/7",
        "head": {"sha": "abc123", "ref": "feature"},
        "base": {"ref": "main"},
    },
    "repository": {
        "name": "widgets",
        "full_name": "acme/widgets",
        "html_url": "https://github.com/acme/widgets",
        "owner": {"login": "acme"},
    },
    "sender": {"login": "alice"},
}).encode()
signature = "sha256=" + hmac.new(b"hook-secret", payload, hashlib.sha256).hexdigest()


def post(body, sig, delivery="smoke-1"):
    request = urllib.request.Request(
        base + "/webhooks/github",
        data=body,
        method="POST",
        headers={
            "content-type": "application/json",
            "x-github-event": "pull_request",
            "x-github-delivery": delivery,
            "x-hub-signature-256": sig,
        },
    )
    try:
        with urllib.request.urlopen(request) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as error:
        return error.code, None


status, receipt = post(payload, signature)
assert status == 202 and receipt["status"] == "ignored", (status, receipt)
assert post(payload, signature)[0] == 200
assert post(payload + b" ", signature)[0] == 401


def post_json(path, body):
    request = urllib.request.Request(
        base + path,
        data=json.dumps(body).encode(),
        method="POST",
        headers={"content-type": "application/json"},
    )
    with urllib.request.urlopen(request) as response:
        assert response.status in (200, 201), response.status
        return json.load(response)


post_json("/api/skills", {
    "name": "rust",
    "description": "Rust guidance",
    "body": "Prefer small functions.",
})
post_json("/api/agents", {
    "name": "code-review",
    "description": "Reviews pull requests",
    "system_prompt": "Review the change.",
    "tools": ["read_file", "post_comment"],
    "skills": ["rust"],
})
post_json("/api/triggers", {
    "name": "review-prs",
    "agent": "code-review",
    "provider": "github",
    "event": "pull_request",
    "repositories": ["acme/widgets"],
    "prompt": "Review {{full_name}} #{{number}}",
})

status, failed = post(payload, signature, delivery="smoke-2")
assert status == 202 and failed["status"] == "failed", (status, failed)
assert "model is not configured" in failed["reason"], failed
with urllib.request.urlopen(base + "/api/runs") as response:
    assert json.load(response) == []

with urllib.request.urlopen(base + "/api/deliveries") as response:
    rows = json.load(response)
assert len(rows) == 2, rows
ignored = next(row for row in rows if row["provider_delivery_id"] == "smoke-1")
assert ignored["status"] == "ignored" and ignored["run_id"] is None, ignored
with urllib.request.urlopen(base + "/api/deliveries/" + ignored["id"]) as response:
    one = json.load(response)
assert one["status"] == "ignored" and one["run_id"] is None, one
print("webhooks OK")
PY
```

## 9. Telemetry relay smoke test

Starts a throwaway mock collector, a throwaway Postgres container, and a server
pointed at the collector, on ports the OS picks.

```sh
set -euo pipefail
DATA=$(mktemp -d "${TMPDIR:-/tmp}/workbench-relay.XXXXXX")
free_port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])'; }
COLLECTOR_PORT=$(free_port)
PORT=$(free_port)
DB=workbench-relay-$$
docker run -d --name "$DB" -p 127.0.0.1::5432 \
  -e POSTGRES_USER=workbench -e POSTGRES_PASSWORD=workbench \
  -e POSTGRES_DB=workbench postgres:17-alpine >/dev/null
DB_PORT=$(docker port "$DB" 5432/tcp | head -1 | sed 's/.*://')
for _ in $(seq 1 60); do
  docker exec "$DB" psql -U workbench -d workbench -c 'SELECT 1' >/dev/null 2>&1 && break
  sleep 0.5
done
cat >"$DATA/collector.py" <<'PY'
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers.get("content-length", 0)))
        print(self.path, "authorization=" + str(self.headers.get("authorization")), flush=True)
        self.send_response(202)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", "2")
        self.end_headers()
        self.wfile.write(b"{}")

    def log_message(self, *args):
        pass


HTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
PY
python3 "$DATA/collector.py" "$COLLECTOR_PORT" >>"$DATA/collector.log" 2>&1 &
COLLECTOR_PID=$!
cargo build -p workbench-server
WORKBENCH_ADDR=127.0.0.1:$PORT WORKBENCH_DATA_DIR="$DATA" \
WORKBENCH_DATABASE_URL="postgres://workbench:workbench@127.0.0.1:$DB_PORT/workbench" \
OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:$COLLECTOR_PORT \
OTEL_EXPORTER_OTLP_HEADERS='authorization=Bearer%20verify' \
  ./target/debug/workbench serve >"$DATA/server.log" 2>&1 &
PID=$!
trap 'kill $PID $COLLECTOR_PID 2>/dev/null || true; docker rm -f "$DB" >/dev/null 2>&1 || true; rm -rf "$DATA"' EXIT
for _ in $(seq 1 100); do curl -fsS "http://127.0.0.1:$PORT/api/health" >/dev/null 2>&1 && break; sleep 0.2; done

# Backend export: the requests above produced spans; the batch processor
# sends them after its default 5 s delay.
sleep 7
grep -q '^/v1/traces authorization=Bearer verify$' "$DATA/collector.log"
: >"$DATA/collector.log"

curl -fsS "http://127.0.0.1:$PORT/" | grep -q 'id="workbench-telemetry"'

[ "$(curl -sS -o /dev/null -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/otlp/v1/traces" \
  -H 'content-type: application/json' -d '{"resourceSpans":[]}')" = "202" ]
grep -q '^/v1/traces authorization=Bearer verify$' "$DATA/collector.log"
[ "$(curl -sS -o /dev/null -w '%{http_code}' -X POST "http://127.0.0.1:$PORT/otlp/v1/traces" \
  -H 'content-type: text/plain' -d 'x')" = "415" ]
```

A request to the server must produce a backend export on the collector's
`/v1/traces` within about 5 s. The console page must embed
`workbench-telemetry`. The relay must return the collector's `202`, and the
collector must log the server's `authorization` header, which the browser
never sent. A `text/plain` body must return `415`.

## 10. Customer-loop smoke test

Use the local Postgres server, a fresh database, an ephemeral HTTP port, and a
temporary data directory. This path creates only throwaway organizations,
projects, contacts, decisions, sheets, and intake records. It does not call an
external service.

```sh
set -euo pipefail
df -h /
PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1]); s.close()')
DATA=$(mktemp -d "${TMPDIR:-/tmp}/workbench-customer.XXXXXX")
DB=workbench-customer-$$
BASE_DATABASE_URL="${WORKBENCH_TEST_POSTGRES_URL:-postgres://workbench@127.0.0.1:55433/workbench}"
DATABASE_URL=$(python3 - "$BASE_DATABASE_URL" "$DB" <<'PY'
from urllib.parse import urlsplit, urlunsplit
import sys
base, database = sys.argv[1:]
url = urlsplit(base)
print(urlunsplit((url.scheme, url.netloc, "/" + database, url.query, url.fragment)))
PY
)
PID=
cleanup() {
  if [ -n "$PID" ]; then kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; fi
  dropdb --if-exists --maintenance-db="$BASE_DATABASE_URL" "$DB" >/dev/null 2>&1 || true
  rm -rf "$DATA"
}
trap cleanup EXIT
createdb --maintenance-db="$BASE_DATABASE_URL" "$DB"
CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target" cargo build -p workbench-server
WORKBENCH_ADDR=127.0.0.1:$PORT WORKBENCH_DATA_DIR="$DATA" \
WORKBENCH_DATABASE_URL="$DATABASE_URL" \
WORKBENCH_CUSTOMER_LINK_SECRET=customer-smoke-secret-at-least-32-bytes \
  ./target/debug/workbench serve >"$DATA/server.log" 2>&1 &
PID=$!
for _ in $(seq 1 100); do curl -fsS "http://127.0.0.1:$PORT/api/health" >/dev/null 2>&1 && break; sleep 0.2; done

python3 scripts/verify_customer_loop.py "$PORT" "$DATABASE_URL" "$DATA"
```

The script creates an org and project, creates a contact, sets required intake
fields, and seeds one `customer-question` in the project's first board stage.
It issues a sheet containing that decision. It confirms that protected sheet
metadata has no token, the public read renders the question, and a public answer
appears in org decision history with the sheet and contact attribution. It
submits a CSV with a missing required field. It confirms that intake status
includes a `data-gap`, its digest, header, and row count. The script makes
enough public requests to reach 60 total, then confirms request 61 returns
`429`.

Run the focused integration tests against the same fresh database contract to
verify OIDC protection and the exact MCP tool inventory and reads:

```sh
CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target" cargo test -p workbench-server --test http_api customer_http_routes_scope_and_redact_links_and_answers -- --exact
CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target" cargo test -p workbench-server --test auth oidc_exempts_only_the_three_customer_link_routes -- --exact
CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target" cargo test -p workbench-server --test mcp customer_sheet_mcp_read_is_project_scoped_and_redacts_link_token -- --exact
CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target" cargo test -p workbench-server --test mcp customer_intake_mcp_read_is_project_scoped -- --exact
CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$PWD/target" cargo test -p workbench-server --test mcp tool_inventory_is_project_first -- --exact
```

These tests use disposable fixtures. Do not point them at a shared database or
use real customer data.

## What this covers

- Customer HTTP contracts: contact and profile setup, one-time link replacement, public sheet rendering, scoped answers, CSV gap questions, intake summaries, rate limiting, and the 2 MiB body cap (`customer_http_routes_scope_and_redact_links_and_answers`).
- Pipeline transitions, per-project ordering, and terminal state (unit tests).
- Decision propagation answers, recorded outputs, discovery retries, and reconciliation (HTTP and integration tests).
- Postgres persistence and restart recovery (unit tests).
- Repository commit/push and deployment pointer behavior (unit tests).
- Artifact validation and HTML escaping (unit tests).
- MCP discovery, `initialize` method-not-found, 66-tool inventory, skills list and digests, HTTP transport, submission, waiting,
  rename, delete, health, invalid input (unit tests).
- Webhook signature verification, normalization, owner scope, idempotent
  delivery storage, trigger dispatch, and delivery reads (unit and integration
  tests).
- Auth config, sessions, bearer credentials, login callback, surface protection
  (unit and integration tests).
- Chat endpoint validation, SSE frames, tool execution, turn bound, and
  cancellation (unit tests).
- Threads: create, list by project, rename, read back, and delete through the
  real binary (step 2). Durable progress, so a run that dies keeps an
  incomplete reply (integration tests).
- Write-tool approvals: a write tool pauses with `requires_action`; allow,
  deny, unknown, and replayed decisions resolve server-side; the rest of a
  paused turn runs on resume; and resumes share the eight-turn bound
  (integration tests). The console's Allow round trip, reload with a pending
  approval, deny, tool error cards, and Markdown are covered by
  `pnpm test:e2e` and `pnpm test`.
- UI SSE parser, project API client, and build (`pnpm test`, `pnpm build`).
- UI production bundle boots and renders the console (`pnpm test:e2e`, which
  builds and serves the bundle with `vite preview`).
- PWA: manifest, icons and a build-stamped `sw.js` in the build output; the
  worker's precache, cache replacement, offline shell and pass-through rules
  (`pnpm test`); the production bundle registering the worker and reloading
  offline into the cached shell with the offline banner (`pnpm test:e2e`);
  public install files and cache headers (step 3).
- UI sidebar: create, select, rename, and delete projects. Open `/` against the
  smoke-test server and confirm the sidebar updates without a reload. When a
  browser is unavailable, the project API calls above cover the same paths.
- Live updates: `GET /api/events` starts with `resync`, carries `event:` and
  `id:` frames, and forwards `project.created`/`project.updated`. In a browser,
  open two tabs, mutate a project in one, and confirm the other updates; start
  an attempt and confirm its card advances stage and exposes the deployment
  link without a reload.
- Real binary: create project, submit attempt, deploy, served page, console
  shell, HTTP MCP, chat stream or `503` (steps 2-3).
- Container image builds, contains git, becomes healthy, serves the API (step 4).
- Deploy script request shapes and failure modes (step 5).
- Telemetry relay: console settings handoff, injected `authorization` header on
  forwarded exports, `415` for other content types, and backend export to the
  collector (step 8). Other statuses and the size cap are covered by
  `crates/workbench-server/tests/relay.rs`.

## Organization invite smoke test

The auth integration fixture creates two throwaway API identities, a temporary
Postgres database, and a temporary data directory. `TestDatabase` assigns an
ephemeral port, and dropping the fixture removes the container and files. Run
the smoke test with:

```sh
CARGO_TARGET_DIR="$PWD/target-worktree" CARGO_INCREMENTAL=0 \
  cargo test -p workbench-server --test auth \
  org_invite_smoke_uses_a_second_identity_and_org_app_url -- --exact
```

The test creates an organization as the owner, creates a member invite,
accepts it with the second identity, creates a project, and checks that the
project URL is `/apps/<org-slug>/smoke-app/`.
