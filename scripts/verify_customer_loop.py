import json
import os
import subprocess
import sys
import urllib.error
import urllib.request
import uuid


port, database_url, data_dir = sys.argv[1:]
base = f"http://127.0.0.1:{port}"

assert subprocess.check_output(
    ["psql", database_url, "-At", "-c", "SELECT COUNT(*) FROM projects"], text=True
).strip() == "0"
request_openapi = urllib.request.urlopen(base + "/openapi.json")
with request_openapi as response:
    status, openapi = response.status, json.loads(response.read())
assert status == 200 and openapi["openapi"].startswith("3.1")
expected_routes = {
    ("get", "/api/projects/{id}/customer-contacts"),
    ("post", "/api/projects/{id}/customer-contacts"),
    ("patch", "/api/projects/{id}/customer-contacts/{contact_id}"),
    ("get", "/api/projects/{id}/customer-sheets"),
    ("post", "/api/projects/{id}/customer-sheets"),
    ("get", "/api/projects/{id}/customer-sheets/{sheet_id}"),
    ("post", "/api/projects/{id}/customer-sheets/{sheet_id}/link"),
    ("post", "/api/projects/{id}/customer-sheets/{sheet_id}/revoke"),
    ("get", "/api/projects/{id}/customer-intake/profile"),
    ("put", "/api/projects/{id}/customer-intake/profile"),
    ("get", "/api/projects/{id}/customer-intakes"),
    ("get", "/api/projects/{id}/customer-intakes/{intake_id}"),
    ("get", "/customer/sheets/{token}"),
    ("post", "/customer/sheets/{token}/decisions/{decision_id}/answer"),
    ("post", "/customer/sheets/{token}/intake"),
}
actual_routes = {
    (method, path)
    for path in openapi["paths"]
    if "customer" in path
    for method in openapi["paths"][path]
    if method in {"get", "post", "patch", "put"}
}
assert actual_routes == expected_routes, (actual_routes, expected_routes)


def request(path, method="GET", body=None, headers=None):
    data = body if isinstance(body, bytes) else (None if body is None else json.dumps(body).encode())
    request_headers = headers or ({"content-type": "application/json"} if data else {})
    req = urllib.request.Request(base + path, data=data, method=method, headers=request_headers)
    try:
        with urllib.request.urlopen(req) as response:
            return response.status, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.read()


def post(path, body):
    status, data = request(path, "POST", body)
    assert status in (200, 201), (status, data)
    return json.loads(data)


org = post("/api/orgs", {"name": "Customer Smoke " + uuid.uuid4().hex[:8]})
project = post(f"/api/orgs/{org['id']}/projects", {"name": "Customer Smoke Project"})
project_id = project["id"]
contact = post(
    f"/api/projects/{project_id}/customer-contacts",
    {"label": "Throwaway contact", "language_tag": "en"},
)
status, profile_data = request(
    f"/api/projects/{project_id}/customer-intake/profile",
    "PUT",
    {"required_fields": ["name", "email"]},
)
assert status == 200, (status, profile_data)
profile = json.loads(profile_data)
stage_id = subprocess.check_output(
    [
        "psql",
        database_url,
        "-q",
        "-At",
        "-c",
        f"SELECT id FROM board_stages WHERE project_id='{project_id}' ORDER BY position LIMIT 1",
    ],
    text=True,
).strip()
decision_id = subprocess.check_output(
    [
        "psql",
        database_url,
        "-q",
        "-At",
        "-c",
        "INSERT INTO work_items "
        "(id,project_id,board_stage_id,title,kind,position,decision_kind,question,options,blocking,audience,answer_state,dedupe_key,created_at,updated_at) "
        f"VALUES (gen_random_uuid(),'{project_id}','{stage_id}','Customer question','decision',999,'customer-question',"
        "'Which name should we use?','[]','informational','customer','open','verify-customer-question',now(),now()) RETURNING id",
    ],
    text=True,
).strip()
issued = post(
    f"/api/projects/{project_id}/customer-sheets",
    {"contact_id": contact["id"], "decision_ids": [decision_id], "intake_profile_id": profile["id"]},
)
sheet, token = issued["sheet"], issued["token"]
status, metadata = request(f"/api/projects/{project_id}/customer-sheets/{sheet['id']}")
assert status == 200 and token.encode() not in metadata
status, page = request(f"/customer/sheets/{token}")
assert status == 200 and b"Which name should we use?" in page
status, _ = request(
    f"/customer/sheets/{token}/decisions/{decision_id}/answer", "POST", {"answer": "Use Ada"}
)
assert status == 200, status

status, _ = request(
    f"/customer/sheets/{token}/intake",
    "POST",
    b"name\nAda\n",
    {"content-type": "text/csv"},
)
assert status == 200, status
status, intakes_data = request(f"/api/projects/{project_id}/customer-intakes")
assert status == 200
intake = json.loads(intakes_data)[0]
assert intake["row_count"] == 1 and intake["gaps"], intake
assert intake.get("content_digest"), intake
assert set(intake) == {
    "id", "project_id", "sheet_id", "profile_id", "submitted_at",
    "content_digest", "header", "row_count", "gaps",
}, intake
history_status, history_data = request(
    f"/api/orgs/{org['id']}/decisions/{decision_id}/history"
)
assert history_status == 200
history = json.loads(history_data)
assert history["events"][-1]["actor_context"]["sheet_id"] == sheet["id"]
assert history["events"][-1]["actor_context"]["contact_id"] == contact["id"]

for _ in range(57):
    assert request(f"/customer/sheets/{token}")[0] == 200
assert request(f"/customer/sheets/{token}")[0] == 429

env = dict(os.environ)
env["WORKBENCH_DATABASE_URL"] = database_url
env["WORKBENCH_DATA_DIR"] = data_dir
env["WORKBENCH_STDIO_SUBJECT"] = "local"
process = subprocess.Popen(
    ["./target/debug/workbench", "mcp"],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    text=True,
    env=env,
)
next_id = 0


def mcp_call(method, params=None):
    global next_id
    next_id += 1
    params = dict(params or {})
    params.setdefault(
        "_meta",
        {
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": {"name": "verify", "version": "0"},
            "io.modelcontextprotocol/clientCapabilities": {},
        },
    )
    process.stdin.write(
        json.dumps({"jsonrpc": "2.0", "id": next_id, "method": method, "params": params}) + "\n"
    )
    process.stdin.flush()
    return json.loads(process.stdout.readline())


def mcp_tool(name, arguments):
    result = mcp_call("tools/call", {"name": name, "arguments": arguments})["result"]
    assert not result.get("isError"), result
    return json.loads(result["content"][0]["text"])


inventory = sorted(item["name"] for item in mcp_call("tools/list")["result"]["tools"])
assert "read_customer_sheet" in inventory and "get_customer_intake" in inventory
assert not any("customer" in name and name not in {"read_customer_sheet", "get_customer_intake"} for name in inventory)
assert mcp_tool("read_customer_sheet", {"project_id": project_id, "sheet_id": sheet["id"]})["id"] == sheet["id"]
assert mcp_tool("get_customer_intake", {"project_id": project_id, "intake_id": intake["id"]})["id"] == intake["id"]
process.stdin.close()
process.wait(timeout=10)
assert process.returncode == 0
print("customer loop OK")
