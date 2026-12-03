mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{json, Value};
use workbench_core::api;
use workbench_server::mcp::Toolset;

async fn tool(server: &workbench_server::Server, name: &str, arguments: Value) -> Value {
    Toolset::new(server.factory.clone())
        .call(name, arguments)
        .await
        .expect("tool should be dispatched")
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
    let tools = Toolset::new(server.factory.clone()).tools();
    let tool_names: Vec<String> = tools["tools"]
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

fn seed_repository(dir: &std::path::Path) -> String {
    let bare = dir.join("contract-workspace.git");
    let work = dir.join("contract-workspace");
    let git = |cwd: &std::path::Path, args: &[&str]| {
        let status = std::process::Command::new("git")
            .current_dir(cwd)
            .args(args)
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?} failed");
    };
    git(
        dir,
        &[
            "init",
            "--bare",
            "--initial-branch=main",
            bare.to_str().unwrap(),
        ],
    );
    git(
        dir,
        &["init", "--initial-branch=main", work.to_str().unwrap()],
    );
    std::fs::write(work.join("README.md"), "# Contract\n").unwrap();
    git(&work, &["add", "--all"]);
    git(
        &work,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@localhost",
            "commit",
            "-m",
            "seed",
        ],
    );
    git(
        &work,
        &[
            "push",
            &format!("file://{}", bare.display()),
            "HEAD:refs/heads/main",
        ],
    );
    format!("file://{}", bare.display())
}

#[tokio::test]
async fn workspace_operations_work_over_http_and_mcp() {
    let (server, dir, _db) = test_server().await;
    let router = server.router();
    let repository_url = seed_repository(dir.path());

    let project = call(
        &router,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Contract CodeWorkspace", "repository_url": repository_url })),
    )
    .await;
    assert_eq!(project.status(), StatusCode::CREATED);
    let project = json(project).await;
    let project_id = project["id"].as_str().unwrap().to_string();

    let thread = call(
        &router,
        Method::POST,
        "/api/threads",
        Some(json!({ "title": "HTTP work", "project_id": project_id })),
    )
    .await;
    let thread = json(thread).await;
    let thread_id = thread["id"].as_str().unwrap().to_string();

    let opened = call(
        &router,
        Method::POST,
        "/api/workspaces",
        Some(json!({ "thread_id": thread_id })),
    )
    .await;
    assert_eq!(opened.status(), StatusCode::CREATED);
    let workspace = json(opened).await;
    let workspace_id = workspace["id"].as_str().unwrap().to_string();

    assert_eq!(
        call(
            &router,
            Method::GET,
            &format!("/api/workspaces/{workspace_id}/files"),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::PUT,
            &format!("/api/workspaces/{workspace_id}/file"),
            Some(json!({ "path": "src/lib.rs", "content": "pub fn v() -> u8 { 1 }\n" })),
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::GET,
            &format!("/api/workspaces/{workspace_id}/file?path=src/lib.rs"),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::GET,
            &format!("/api/workspaces/{workspace_id}/diff"),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::POST,
            &format!("/api/workspaces/{workspace_id}/checks"),
            Some(json!({ "check": "fmt" })),
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::POST,
            &format!("/api/workspaces/{workspace_id}/publish"),
            Some(json!({ "title": "Contract change" })),
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::DELETE,
            &format!("/api/workspaces/{workspace_id}/file?path=src/lib.rs"),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &router,
            Method::DELETE,
            &format!("/api/workspaces/{workspace_id}"),
            None,
        )
        .await
        .status(),
        StatusCode::OK
    );

    let project_id: uuid::Uuid = project_id.parse().unwrap();
    let mcp_thread = server
        .conversations()
        .create_thread("MCP work", Some(project_id))
        .await
        .unwrap();
    let opened = tool(
        &server,
        "open_workspace",
        json!({ "thread_id": mcp_thread.id }),
    )
    .await;
    assert_eq!(opened["isError"], false, "{opened}");
    let workspace_id = payload(&opened)["id"].as_str().unwrap().to_string();

    for (name, arguments) in [
        ("list_workspace_files", json!({ "id": workspace_id })),
        (
            "read_workspace_file",
            json!({ "id": workspace_id, "path": "README.md" }),
        ),
        (
            "write_workspace_file",
            json!({ "id": workspace_id, "path": "src/lib.rs", "content": "pub fn v() {}\n" }),
        ),
        ("get_workspace_diff", json!({ "id": workspace_id })),
        (
            "run_workspace_check",
            json!({ "id": workspace_id, "check": "fmt" }),
        ),
        (
            "publish_workspace",
            json!({ "id": workspace_id, "title": "MCP change" }),
        ),
        (
            "delete_workspace_file",
            json!({ "id": workspace_id, "path": "src/lib.rs" }),
        ),
        ("close_workspace", json!({ "id": workspace_id })),
    ] {
        let result = tool(&server, name, arguments).await;
        assert_eq!(result["isError"], false, "{name} returned {result}");
    }
}
