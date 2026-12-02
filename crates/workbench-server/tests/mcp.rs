mod common;

use std::process::Stdio;
use std::time::Duration;

use common::test_server;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;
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
    let (server, _dir) = test_server().await;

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
            "create_project",
            "list_projects",
            "get_project",
            "submit_attempt",
            "list_attempts",
            "get_attempt",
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
    assert_eq!(required("get_project"), json!(["id"]));
    assert_eq!(required("submit_attempt"), json!(["project_id", "prompt"]));
    assert_eq!(required("list_attempts"), json!(["id"]));
    assert_eq!(required("get_attempt"), json!(["id"]));
    assert!(required("create_project").is_null());
    assert!(required("list_projects").is_null());
}

#[tokio::test]
async fn create_and_list_projects() {
    let (server, _dir) = test_server().await;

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
    let (server, _dir) = test_server().await;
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
    let (server, _dir) = test_server().await;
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
    let (server, _dir) = test_server().await;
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
    let (server, _dir) = test_server().await;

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
    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_workbench"));
    command
        .arg("mcp")
        .env("WORKBENCH_DATA_DIR", dir.path())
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
    assert_eq!(tools_of(&messages[1]).len(), 6);
    assert!(
        !output.stderr.is_empty(),
        "logs belong on stderr, not stdout"
    );
}
