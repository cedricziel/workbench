mod common;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use std::process::Stdio;
use std::time::Duration;
use tower::ServiceExt;

use common::test_server;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;
use workbench_core::{Attempt, Stage};
use workbench_server::mcp::{handle_line, handle_message};
use workbench_server::Server;

async fn rpc(server: &Server, message: Value) -> Value {
    handle_message(&server.factory, message)
        .await
        .expect("request should be answered")
}

async fn tool_call(server: &Server, name: &str, arguments: Value) -> Value {
    let response = rpc(
        server,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }),
    )
    .await;
    response["result"].clone()
}

fn payload(result: &Value) -> Value {
    let text = result["content"][0]["text"].as_str().expect("text content");
    serde_json::from_str(text).expect("tool payload is JSON")
}

fn tools_of(response: &Value) -> Vec<Value> {
    response["result"]["tools"]
        .as_array()
        .expect("tools array")
        .clone()
}

#[tokio::test]
async fn tool_inventory_is_project_first() {
    let (server, _dir, _db) = test_server().await;

    let response = rpc(
        &server,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    let tools = tools_of(&response);
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "get_health",
            "create_project",
            "list_projects",
            "get_project",
            "update_project",
            "delete_project",
            "submit_attempt",
            "list_attempts",
            "get_attempt",
            "get_overview",
            "get_board",
            "create_stage",
            "update_stage",
            "delete_stage",
            "create_work_item",
            "get_work_item",
            "update_work_item",
            "move_work_item",
            "delete_work_item",
            "start_work_item",
            "list_deliveries",
            "get_delivery",
            "list_agents",
            "create_agent",
            "get_agent",
            "update_agent",
            "delete_agent",
            "list_skills",
            "create_skill",
            "get_skill",
            "update_skill",
            "delete_skill",
            "list_triggers",
            "create_trigger",
            "get_trigger",
            "update_trigger",
            "delete_trigger",
            "list_runs",
            "get_run",
            "wait_for_attempt",
        ]
    );

    for tool in &tools {
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object", "{} schema type", tool["name"]);
        assert_eq!(
            schema["additionalProperties"], false,
            "{} forbids extra arguments",
            tool["name"]
        );
    }

    let required = |name: &str| -> Value {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .map(|tool| tool["inputSchema"]["required"].clone())
            .unwrap_or(Value::Null)
    };
    assert_eq!(required("submit_attempt"), json!(["project_id", "prompt"]));
    assert_eq!(required("list_attempts"), json!(["id"]));
    assert_eq!(required("get_attempt"), json!(["id"]));
    assert_eq!(required("wait_for_attempt"), json!(["id"]));
    assert_eq!(required("update_project"), json!(["id", "name"]));
    assert_eq!(required("delete_project"), json!(["id"]));
    assert!(required("create_project").is_null());
    assert!(required("list_projects").is_null());
    assert!(required("get_project").is_null());
    assert!(required("get_health").is_null());
}

#[tokio::test]
async fn create_and_list_projects() {
    let (server, _dir, _db) = test_server().await;

    let created = tool_call(&server, "create_project", json!({ "name": "Coffee Shop" })).await;
    assert_eq!(created["isError"], false);
    let project = payload(&created);
    assert_eq!(project["slug"], "coffee-shop");
    assert_eq!(project["url"], "/apps/projects/coffee-shop/");
    assert!(Uuid::parse_str(project["id"].as_str().unwrap()).is_ok());
    assert!(!project["repository_url"].as_str().unwrap().is_empty());

    let listed = tool_call(&server, "list_projects", json!({})).await;
    assert_eq!(listed["isError"], false);
    let projects = payload(&listed);
    assert_eq!(projects.as_array().unwrap().len(), 1);
    assert_eq!(projects[0]["id"], project["id"]);

    let invalid = tool_call(&server, "create_project", json!({ "name": 42 })).await;
    assert_eq!(invalid["isError"], true);

    let unknown_argument = tool_call(&server, "create_project", json!({ "slug": "x" })).await;
    assert_eq!(unknown_argument["isError"], true);

    let listed = payload(&tool_call(&server, "list_projects", json!({})).await);
    assert_eq!(
        listed.as_array().unwrap().len(),
        1,
        "invalid calls create nothing"
    );
}

#[tokio::test]
async fn get_project_requires_a_known_uuid() {
    let (server, _dir, _db) = test_server().await;
    let project = payload(&tool_call(&server, "create_project", json!({})).await);

    let missing = tool_call(&server, "get_project", json!({})).await;
    assert_eq!(missing["isError"], true);

    let unknown = tool_call(
        &server,
        "get_project",
        json!({ "id": Uuid::new_v4().to_string() }),
    )
    .await;
    assert_eq!(unknown["isError"], true);
    assert!(payload(&unknown)["error"]
        .as_str()
        .unwrap()
        .contains("project not found"));

    let found = tool_call(
        &server,
        "get_project",
        json!({ "id": project["id"].clone() }),
    )
    .await;
    assert_eq!(found["isError"], false);
    assert_eq!(payload(&found)["slug"], "project");
}

#[tokio::test]
async fn submit_attempt_requires_project_and_prompt() {
    let (server, _dir, _db) = test_server().await;
    let project = payload(&tool_call(&server, "create_project", json!({ "name": "notes" })).await);
    let project_id = project["id"].as_str().unwrap().to_string();

    for arguments in [
        json!({ "prompt": "add a page" }),
        json!({ "project_id": project_id.clone() }),
        json!({ "project_id": project_id.clone(), "prompt": "   " }),
        json!({ "project_id": Uuid::new_v4().to_string(), "prompt": "add a page" }),
    ] {
        let result = tool_call(&server, "submit_attempt", arguments).await;
        assert_eq!(result["isError"], true);
    }

    let counts = server.factory.counts().await.unwrap();
    assert_eq!(counts.attempts, 0, "rejected calls create no attempts");

    let attempt = tool_call(
        &server,
        "submit_attempt",
        json!({ "project_id": project_id, "prompt": "add a contact page" }),
    )
    .await;
    assert_eq!(attempt["isError"], false);
    let attempt = payload(&attempt);
    assert_eq!(attempt["project_id"], project_id.as_str());
    assert_eq!(attempt["stage"], "queued");
    assert!(Uuid::parse_str(attempt["id"].as_str().unwrap()).is_ok());
}

#[tokio::test]
async fn attempts_are_listed_per_project_and_readable_by_id() {
    let (server, _dir, _db) = test_server().await;
    let alpha = payload(&tool_call(&server, "create_project", json!({ "name": "alpha" })).await);
    let beta = payload(&tool_call(&server, "create_project", json!({ "name": "beta" })).await);
    let alpha_id = alpha["id"].as_str().unwrap();
    let beta_id = beta["id"].as_str().unwrap();

    let first = payload(
        &tool_call(
            &server,
            "submit_attempt",
            json!({ "project_id": alpha_id, "prompt": "first" }),
        )
        .await,
    );
    let second = payload(
        &tool_call(
            &server,
            "submit_attempt",
            json!({ "project_id": alpha_id, "prompt": "second" }),
        )
        .await,
    );
    tool_call(
        &server,
        "submit_attempt",
        json!({ "project_id": beta_id, "prompt": "other" }),
    )
    .await;

    let listed = payload(&tool_call(&server, "list_attempts", json!({ "id": alpha_id })).await);
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["id"], second["id"]);
    assert_eq!(listed[1]["id"], first["id"]);
    assert!(listed
        .iter()
        .all(|attempt| attempt["project_id"] == alpha_id));

    let read = tool_call(&server, "get_attempt", json!({ "id": first["id"].clone() })).await;
    assert_eq!(read["isError"], false);
    let read = payload(&read);
    assert_eq!(read["id"], first["id"]);
    assert!(read["logs"].is_array());

    let missing_id = tool_call(&server, "get_attempt", json!({})).await;
    assert_eq!(missing_id["isError"], true);

    let unknown = tool_call(
        &server,
        "get_attempt",
        json!({ "id": Uuid::new_v4().to_string() }),
    )
    .await;
    assert_eq!(unknown["isError"], true);
    assert!(payload(&unknown)["error"]
        .as_str()
        .unwrap()
        .contains("attempt not found"));
}

#[tokio::test]
async fn transport_contract_is_unchanged() {
    let (server, _dir, _db) = test_server().await;

    let initialized = rpc(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": { "name": "test" } }
        }),
    )
    .await;
    assert_eq!(initialized["result"]["serverInfo"]["name"], "workbench");
    assert!(initialized["result"]["capabilities"]["tools"].is_object());

    let notification = handle_message(
        &server.factory,
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )
    .await;
    assert!(notification.is_none(), "notifications are not answered");

    let unknown_tool = rpc(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "submit_request", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(unknown_tool["error"]["code"], -32602);
    assert!(unknown_tool.get("result").is_none());
    assert!(unknown_tool["error"]["message"]
        .as_str()
        .unwrap()
        .contains("submit_request"));

    let unknown_method = rpc(
        &server,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" }),
    )
    .await;
    assert_eq!(unknown_method["error"]["code"], -32601);

    let parse_error = handle_line(&server.factory, "{not json")
        .await
        .expect("parse errors are answered");
    assert_eq!(parse_error["error"]["code"], -32700);
}

#[tokio::test]
async fn stdio_writes_only_json_rpc_on_stdout() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = workbench_core::test_support::TestDatabase::start().await;
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_workbench"));
    command
        .arg("mcp")
        .env("WORKBENCH_DATA_DIR", dir.path())
        .env("WORKBENCH_DATABASE_URL", db.url())
        .env_remove("WORKBENCH_FORGEJO_HOST")
        .env_remove("WORKBENCH_FORGEJO_OWNER")
        .env_remove("WORKBENCH_FORGEJO_REPO_PREFIX")
        .env_remove("WORKBENCH_FORGEJO_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = command.spawn().expect("spawn workbench mcp");
    let mut stdin = child.stdin.take().expect("stdin");
    let requests = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": { "name": "test" } }
        }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    ];
    for request in requests {
        stdin
            .write_all(format!("{request}\n").as_bytes())
            .await
            .expect("write request");
    }
    drop(stdin);

    let output = tokio::time::timeout(Duration::from_secs(60), child.wait_with_output())
        .await
        .expect("mcp server exits on stdin EOF")
        .expect("mcp server output");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    let messages: Vec<Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("every stdout line is JSON"))
        .collect();
    assert_eq!(messages.len(), 2, "notification is not answered");
    assert_eq!(messages[0]["id"], 1);
    assert_eq!(messages[0]["result"]["serverInfo"]["name"], "workbench");
    assert_eq!(messages[1]["id"], 2);
    assert_eq!(tools_of(&messages[1]).len(), 40);
    assert!(
        !output.stderr.is_empty(),
        "logs belong on stderr, not stdout"
    );
}

#[tokio::test]
async fn project_management_tools_rename_and_soft_delete() {
    let (server, _dir, _db) = test_server().await;
    let project =
        payload(&tool_call(&server, "create_project", json!({ "name": "Coffee Shop" })).await);
    let project_id = project["id"].as_str().unwrap().to_string();
    assert!(project["deleted_at"].is_null());

    let renamed = tool_call(
        &server,
        "update_project",
        json!({ "id": project_id.clone(), "name": "  Roastery  " }),
    )
    .await;
    assert_eq!(renamed["isError"], false);
    let renamed = payload(&renamed);
    assert_eq!(renamed["name"], "Roastery");
    assert_eq!(renamed["slug"], "coffee-shop");

    for arguments in [
        json!({ "id": project_id.clone(), "name": "   " }),
        json!({ "id": project_id.clone() }),
        json!({ "name": "No id" }),
        json!({ "id": Uuid::new_v4().to_string(), "name": "Missing" }),
    ] {
        let result = tool_call(&server, "update_project", arguments).await;
        assert_eq!(result["isError"], true);
    }

    let extra = tool_call(
        &server,
        "update_project",
        json!({ "id": project_id.clone(), "name": "X", "slug": "x" }),
    )
    .await;
    assert_eq!(extra["isError"], true);

    let health = payload(&tool_call(&server, "get_health", json!({})).await);
    assert_eq!(
        health,
        json!({ "status": "ok", "projects": 1, "attempts": 0 })
    );

    let deleted = tool_call(
        &server,
        "delete_project",
        json!({ "id": project_id.clone() }),
    )
    .await;
    assert_eq!(deleted["isError"], false);
    let deleted = payload(&deleted);
    assert!(!deleted["deleted_at"].is_null());

    let listed = payload(&tool_call(&server, "list_projects", json!({})).await);
    assert!(listed.as_array().unwrap().is_empty());

    let unknown = tool_call(&server, "get_project", json!({ "id": project_id.clone() })).await;
    assert_eq!(unknown["isError"], true);

    let repeat = tool_call(&server, "delete_project", json!({ "id": project_id })).await;
    assert_eq!(repeat["isError"], true);

    let health = payload(&tool_call(&server, "get_health", json!({})).await);
    assert_eq!(
        health,
        json!({ "status": "ok", "projects": 0, "attempts": 0 })
    );
}

#[tokio::test]
async fn get_project_resolves_by_slug_and_rejects_ambiguity() {
    let (server, _dir, _db) = test_server().await;
    let project =
        payload(&tool_call(&server, "create_project", json!({ "name": "Coffee Shop" })).await);

    let by_slug = tool_call(&server, "get_project", json!({ "slug": "coffee-shop" })).await;
    assert_eq!(by_slug["isError"], false);
    assert_eq!(payload(&by_slug)["id"], project["id"]);

    let both = tool_call(
        &server,
        "get_project",
        json!({ "id": project["id"].clone(), "slug": "coffee-shop" }),
    )
    .await;
    assert_eq!(both["isError"], true);

    let neither = tool_call(&server, "get_project", json!({})).await;
    assert_eq!(neither["isError"], true);

    let unknown = tool_call(&server, "get_project", json!({ "slug": "missing" })).await;
    assert_eq!(unknown["isError"], true);
    assert!(payload(&unknown)["error"]
        .as_str()
        .unwrap()
        .contains("project not found"));
}

#[tokio::test]
async fn tool_results_are_structured_and_annotated() {
    let (server, _dir, _db) = test_server().await;

    let created = tool_call(&server, "create_project", json!({ "name": "Coffee Shop" })).await;
    assert_eq!(created["isError"], false);
    assert_eq!(created["structuredContent"]["slug"], "coffee-shop");
    assert_eq!(
        created["content"][0]["text"].as_str().unwrap(),
        serde_json::to_string_pretty(&payload(&created)).unwrap()
    );

    let listed = tool_call(&server, "list_projects", json!({})).await;
    assert!(listed["structuredContent"]["items"].is_array());
    assert_eq!(
        listed["structuredContent"]["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let invalid = tool_call(&server, "get_project", json!({ "slug": "missing" })).await;
    assert_eq!(invalid["isError"], true);
    assert!(invalid.get("structuredContent").is_none());

    let response = rpc(
        &server,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    let tools = tools_of(&response);
    let annotation = |name: &str| -> Value {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .map(|tool| tool["annotations"].clone())
            .unwrap_or(Value::Null)
    };
    for read in [
        "list_projects",
        "get_project",
        "list_attempts",
        "get_attempt",
        "wait_for_attempt",
    ] {
        assert_eq!(annotation(read)["readOnlyHint"], true, "{read}");
        assert_eq!(annotation(read)["destructiveHint"], false, "{read}");
        assert_eq!(annotation(read)["openWorldHint"], false, "{read}");
    }
    for write in ["create_project", "submit_attempt"] {
        assert_eq!(annotation(write)["readOnlyHint"], false, "{write}");
    }
}

#[tokio::test]
async fn initialize_instructions_name_the_workflow() {
    let (server, _dir, _db) = test_server().await;
    let response = rpc(
        &server,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }),
    )
    .await;
    let instructions = response["result"]["instructions"].as_str().unwrap();
    for tool in [
        "create_project",
        "update_project",
        "delete_project",
        "submit_attempt",
        "wait_for_attempt",
    ] {
        assert!(instructions.contains(tool), "instructions mention {tool}");
    }
}

#[tokio::test]
async fn wait_for_attempt_returns_terminal_timeout_and_errors() {
    let (server, _dir, _db) = test_server().await;
    let project = payload(&tool_call(&server, "create_project", json!({ "name": "notes" })).await);
    let project_id = Uuid::parse_str(project["id"].as_str().unwrap()).unwrap();
    let project = server.factory.get_project(project_id).await.unwrap();

    // Dispatch claims any claimable queued attempt, so put a running one ahead
    // of it on the same project to keep this one queued.
    let mut blocker = Attempt::new(&project, "already running");
    blocker.stage = Stage::Generating;
    server
        .factory
        .store()
        .insert_attempt(blocker)
        .await
        .unwrap();
    let queued = Attempt::new(&project, "wait test");
    server
        .factory
        .store()
        .insert_attempt(queued.clone())
        .await
        .unwrap();

    let timed_out = tool_call(
        &server,
        "wait_for_attempt",
        json!({ "id": queued.id, "timeout_ms": 50 }),
    )
    .await;
    assert_eq!(timed_out["isError"], false);
    assert_eq!(payload(&timed_out)["stage"], "queued");

    let mut failed = queued.clone();
    failed.stage = Stage::Failed;
    failed.error = Some("boom".into());
    server
        .factory
        .store()
        .update_attempt(failed.clone())
        .await
        .unwrap();

    let terminal = tool_call(
        &server,
        "wait_for_attempt",
        json!({ "id": failed.id, "timeout_ms": 0 }),
    )
    .await;
    assert_eq!(terminal["isError"], false);
    assert_eq!(payload(&terminal)["stage"], "failed");

    let clamped = tool_call(
        &server,
        "wait_for_attempt",
        json!({ "id": failed.id, "timeout_ms": -100 }),
    )
    .await;
    assert_eq!(clamped["isError"], false);

    let unknown = tool_call(
        &server,
        "wait_for_attempt",
        json!({ "id": Uuid::new_v4(), "timeout_ms": 0 }),
    )
    .await;
    assert_eq!(unknown["isError"], true);

    let invalid = tool_call(
        &server,
        "wait_for_attempt",
        json!({ "id": failed.id, "timeout_ms": "soon" }),
    )
    .await;
    assert_eq!(invalid["isError"], true);
}

async fn http_post(server: &Server, message: Value) -> (StatusCode, Value) {
    let response = common::call_raw(
        &server.router(),
        Method::POST,
        "/mcp",
        Some("application/json"),
        Body::from(message.to_string()),
    )
    .await;
    let status = response.status();
    (status, common::json(response).await)
}

#[tokio::test]
async fn http_transport_is_stateless_and_matches_stdio() {
    let (server, _dir, _db) = test_server().await;

    let (status, initialized) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05", "capabilities": {}, "clientInfo": { "name": "test" } }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(initialized["result"]["serverInfo"]["name"], "workbench");

    let (status, listed) = http_post(
        &server,
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let stdio = rpc(
        &server,
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
    )
    .await;
    assert_eq!(listed["result"], stdio["result"]);

    let (status, created) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "create_project", "arguments": { "name": "HTTP Shop" } }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["result"]["isError"], false);
    assert_eq!(created["result"]["structuredContent"]["slug"], "http-shop");

    let notification = common::call_raw(
        &server.router(),
        Method::POST,
        "/mcp",
        Some("application/json"),
        Body::from(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string()),
    )
    .await;
    assert_eq!(notification.status(), StatusCode::ACCEPTED);
    assert!(common::text(notification).await.is_empty());
}

#[tokio::test]
async fn http_transport_rejects_cross_origin_and_unsupported_methods() {
    let (server, _dir, _db) = test_server().await;

    let request = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::HOST, "workbench.local")
        .header(header::ORIGIN, "http://evil.example")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string(),
        ))
        .unwrap();
    let response = server.router().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let get = common::call(&server.router(), Method::GET, "/mcp", None).await;
    assert_eq!(get.status(), StatusCode::METHOD_NOT_ALLOWED);

    let delete = common::call(&server.router(), Method::DELETE, "/mcp", None).await;
    assert_eq!(delete.status(), StatusCode::METHOD_NOT_ALLOWED);
}
