mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{json, Value};
use workbench_core::api;
use workbench_server::mcp::handle_message;

async fn rpc(server: &workbench_server::Server, message: Value) -> Value {
    handle_message(&server.factory, message)
        .await
        .expect("request should be answered")
}

async fn tool(server: &workbench_server::Server, name: &str, arguments: Value) -> Value {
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

fn operation(id: &str) -> &'static api::Operation {
    api::OPERATIONS
        .iter()
        .find(|operation| operation.id == id)
        .unwrap_or_else(|| panic!("missing operation {id}"))
}

fn assert_status(actual: StatusCode, operation: &api::Operation) {
    assert_eq!(
        actual.as_u16(),
        operation.status,
        "{} {} returned {actual}",
        operation.method,
        operation.path
    );
}

#[tokio::test]
async fn registry_operations_exist_on_http_mcp_and_openapi() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();

    let document = json(call(&router, Method::GET, "/openapi.json", None).await).await;
    let tools = rpc(
        &server,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    let tool_names: Vec<String> = tools["result"]["tools"]
        .as_array()
        .expect("tool list")
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();

    for operation in api::OPERATIONS {
        let method = operation.method.to_ascii_lowercase();
        assert!(
            document["paths"][operation.path].get(&method).is_some(),
            "operation {} missing from openapi",
            operation.id
        );
        assert!(
            tool_names.iter().any(|name| name == operation.mcp.name),
            "operation {} missing from MCP tools",
            operation.id
        );
    }

    let extras: Vec<&String> = tool_names
        .iter()
        .filter(|name| {
            !api::OPERATIONS
                .iter()
                .any(|op| op.mcp.name == name.as_str())
        })
        .collect();
    assert_eq!(
        extras,
        vec!["wait_for_attempt"],
        "only wait_for_attempt may be MCP-only"
    );
}

#[tokio::test]
async fn every_registry_operation_answers_over_http() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();

    let created = call(
        &router,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Contract Shop" })),
    )
    .await;
    assert_status(created.status(), operation("create_project"));
    let created = json(created).await;
    let project_id = created["id"].as_str().unwrap().to_string();

    let project_schema = &document_schema("Project");
    for key in project_schema["properties"].as_object().unwrap().keys() {
        assert!(
            created.get(key).is_some(),
            "project payload missing schema key {key}"
        );
    }

    assert_status(
        call(&router, Method::GET, "/api/projects", None)
            .await
            .status(),
        operation("list_projects"),
    );
    assert_status(
        call(
            &router,
            Method::GET,
            &format!("/api/projects/{project_id}"),
            None,
        )
        .await
        .status(),
        operation("get_project"),
    );
    assert_status(
        call(&router, Method::GET, "/api/health", None)
            .await
            .status(),
        operation("get_health"),
    );
    assert_status(
        call(
            &router,
            Method::PATCH,
            &format!("/api/projects/{project_id}"),
            Some(json!({ "name": "Renamed Shop" })),
        )
        .await
        .status(),
        operation("update_project"),
    );

    let attempt = call(
        &router,
        Method::POST,
        &format!("/api/projects/{project_id}/attempts"),
        Some(json!({ "prompt": "add a contact page" })),
    )
    .await;
    assert_status(attempt.status(), operation("submit_attempt"));
    let attempt = json(attempt).await;
    let attempt_id = attempt["id"].as_str().unwrap().to_string();

    let attempt_schema = &document_schema("Attempt");
    for key in attempt_schema["properties"].as_object().unwrap().keys() {
        assert!(
            attempt.get(key).is_some(),
            "attempt payload missing schema key {key}"
        );
    }

    assert_status(
        call(
            &router,
            Method::GET,
            &format!("/api/projects/{project_id}/attempts"),
            None,
        )
        .await
        .status(),
        operation("list_attempts"),
    );
    assert_status(
        call(
            &router,
            Method::GET,
            &format!("/api/attempts/{attempt_id}"),
            None,
        )
        .await
        .status(),
        operation("get_attempt"),
    );

    let disposable = create_project(&router, Some("Disposable")).await;
    assert_status(
        call(
            &router,
            Method::DELETE,
            &format!("/api/projects/{}", disposable["id"].as_str().unwrap()),
            None,
        )
        .await
        .status(),
        operation("delete_project"),
    );
}

#[tokio::test]
async fn every_registry_operation_is_callable_over_mcp() {
    let (server, _dir, _db) = test_server().await;

    let created = tool(&server, "create_project", json!({ "name": "MCP Contract" })).await;
    assert_eq!(created["isError"], false);
    let project = payload(&created);
    let project_id = project["id"].as_str().unwrap().to_string();

    let attempt = tool(
        &server,
        "submit_attempt",
        json!({ "project_id": project_id, "prompt": "add a page" }),
    )
    .await;
    assert_eq!(attempt["isError"], false);
    let attempt_id = payload(&attempt)["id"].as_str().unwrap().to_string();

    for (name, arguments) in [
        ("get_health", json!({})),
        ("list_projects", json!({})),
        ("get_project", json!({ "id": project_id })),
        (
            "update_project",
            json!({ "id": project_id, "name": "MCP Renamed" }),
        ),
        ("list_attempts", json!({ "id": project_id })),
        ("get_attempt", json!({ "id": attempt_id })),
        ("delete_project", json!({ "id": project_id })),
    ] {
        let result = tool(&server, name, arguments).await;
        assert_eq!(result["isError"], false, "{name} returned {result}");
    }
}

/// Reads one component schema from the live OpenAPI document, so the key check
/// uses the same source the endpoint publishes.
fn document_schema(name: &str) -> Value {
    api::openapi()["components"]["schemas"][name].clone()
}
