mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{json, Value};
use workbench_core::webhook::{Forge, RepoRef, WebhookEvent, WebhookEventKind};
use workbench_core::{Delivery, Run};
use workbench_server::mcp::Toolset;

fn agent_body() -> Value {
    json!({
        "name": "code-review",
        "description": "Reviews pull requests",
        "system_prompt": "Review the change.",
        "tools": ["read_file", "post_comment"],
        "skills": ["rust"],
        "max_turns": 6
    })
}

fn skill_body() -> Value {
    json!({
        "name": "rust",
        "description": "Rust review guidance",
        "body": "Prefer small functions."
    })
}

fn trigger_body() -> Value {
    json!({
        "name": "review-prs",
        "agent": "code-review",
        "provider": "forgejo",
        "event": "pull_request",
        "actions": ["opened", "synchronize"],
        "repositories": ["acme/app-*"],
        "prompt": "Review {{full_name}} #{{number}} by {{actor}}.",
        "enabled": true
    })
}

async fn tool(server: &workbench_server::Server, name: &str, arguments: Value) -> Value {
    Toolset::new(server.factory.clone())
        .call(name, arguments)
        .await
        .expect("tool should be dispatched")
}

#[tokio::test]
async fn skills_agents_and_triggers_round_trip() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();

    let skill = call(&router, Method::POST, "/api/skills", Some(skill_body())).await;
    assert_eq!(skill.status(), StatusCode::CREATED);
    assert_eq!(json(skill).await["body"], "Prefer small functions.");

    let agent = call(&router, Method::POST, "/api/agents", Some(agent_body())).await;
    assert_eq!(agent.status(), StatusCode::CREATED);
    let agent = json(agent).await;
    assert_eq!(agent["max_turns"], 6);
    assert_eq!(agent["skills"][0], "rust");

    let trigger = call(&router, Method::POST, "/api/triggers", Some(trigger_body())).await;
    assert_eq!(trigger.status(), StatusCode::CREATED);
    let trigger = json(trigger).await;
    assert_eq!(trigger["provider"], "forgejo");
    assert_eq!(trigger["event"], "pull_request");
    assert_eq!(trigger["repositories"][0], "acme/app-*");

    let listed = json(call(&router, Method::GET, "/api/agents", None).await).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    let listed = json(call(&router, Method::GET, "/api/skills", None).await).await;
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 7);
    assert_eq!(listed[6]["name"], "rust");
    assert_eq!(listed[6]["builtin"], false);
    let listed = json(call(&router, Method::GET, "/api/triggers", None).await).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);

    let renamed = call(
        &router,
        Method::PATCH,
        "/api/agents/code-review",
        Some(json!({ "max_turns": 4, "description": "Reviews changes" })),
    )
    .await;
    assert_eq!(renamed.status(), StatusCode::OK);
    let renamed = json(renamed).await;
    assert_eq!(renamed["max_turns"], 4);
    assert_eq!(renamed["description"], "Reviews changes");
    assert_eq!(renamed["name"], "code-review");

    let trigger_id = trigger["id"].as_str().unwrap().to_string();
    let disabled = call(
        &router,
        Method::PATCH,
        &format!("/api/triggers/{trigger_id}"),
        Some(json!({ "enabled": false, "actions": [] })),
    )
    .await;
    assert_eq!(disabled.status(), StatusCode::OK);
    let disabled = json(disabled).await;
    assert_eq!(disabled["enabled"], false);
    assert_eq!(disabled["actions"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn built_in_skills_lead_the_list_and_are_read_only() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    call(&router, Method::POST, "/api/skills", Some(skill_body())).await;

    let listed = json(call(&router, Method::GET, "/api/skills", None).await).await;
    let names: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|skill| skill["name"].as_str().unwrap())
        .collect();
    assert_eq!(names[0], "workbench-factory");
    assert_eq!(names.last(), Some(&"rust"));
    assert_eq!(listed[0]["builtin"], true);
    assert!(listed[0]["created_at"].is_null());
    assert_eq!(listed[0]["files"][0]["path"], "SKILL.md");
    let digest = listed[0]["files"][0]["digest"].as_str().unwrap();
    assert!(
        digest.starts_with("sha256:") && digest.len() == 71,
        "{digest}"
    );
    assert_eq!(listed[6]["files"].as_array().unwrap().len(), 1);

    let fetched = call(&router, Method::GET, "/api/skills/shipping-attempts", None).await;
    assert_eq!(fetched.status(), StatusCode::OK);
    assert_eq!(json(fetched).await["builtin"], true);

    let created = call(
        &router,
        Method::POST,
        "/api/skills",
        Some(json!({ "name": "shipping-attempts", "description": "Mine", "body": "Mine." })),
    )
    .await;
    assert_eq!(created.status(), StatusCode::CONFLICT);
    let updated = call(
        &router,
        Method::PATCH,
        "/api/skills/shipping-attempts",
        Some(json!({ "body": "Changed." })),
    )
    .await;
    assert_eq!(updated.status(), StatusCode::CONFLICT);
    let deleted = call(
        &router,
        Method::DELETE,
        "/api/skills/shipping-attempts",
        None,
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::CONFLICT);

    let mut agent = agent_body();
    agent["skills"] = json!(["changing-code"]);
    let rejected = call(&router, Method::POST, "/api/agents", Some(agent)).await;
    assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);

    let hyphens = call(
        &router,
        Method::POST,
        "/api/skills",
        Some(json!({ "name": "two--words", "description": "Two", "body": "Body." })),
    )
    .await;
    assert_eq!(hyphens.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn skill_files_are_readable_over_http_and_mcp() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();

    let response = call(
        &router,
        Method::GET,
        "/api/skills/workbench-factory/file?path=references/tools.md",
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let over_http = json(response).await;
    assert_eq!(over_http["path"], "references/tools.md");
    assert_eq!(over_http["media_type"], "text/markdown");
    assert!(over_http["text"]
        .as_str()
        .unwrap()
        .contains("`wait_for_attempt`"));

    let over_mcp = tool(
        &server,
        "read_skill_file",
        json!({ "name": "workbench-factory", "path": "references/tools.md" }),
    )
    .await;
    assert_eq!(over_mcp["isError"], false, "{over_mcp}");
    assert_eq!(over_mcp["structuredContent"], over_http);

    for (uri, status) in [
        (
            "/api/skills/changing-code/file?path=../workbench-factory/SKILL.md",
            StatusCode::BAD_REQUEST,
        ),
        (
            "/api/skills/changing-code/file?path=/etc/passwd",
            StatusCode::BAD_REQUEST,
        ),
        ("/api/skills/changing-code/file", StatusCode::BAD_REQUEST),
        (
            "/api/skills/changing-code/file?path=missing.md",
            StatusCode::NOT_FOUND,
        ),
        (
            "/api/skills/missing/file?path=SKILL.md",
            StatusCode::NOT_FOUND,
        ),
    ] {
        let response = call(&router, Method::GET, uri, None).await;
        assert_eq!(response.status(), status, "{uri}");
    }

    let traversal = tool(
        &server,
        "read_skill_file",
        json!({ "name": "changing-code", "path": "../workbench-factory/SKILL.md" }),
    )
    .await;
    assert_eq!(traversal["isError"], true);
}

#[tokio::test]
async fn stored_skill_files_render_deterministically() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    let created = call(
        &router,
        Method::POST,
        "/api/skills",
        Some(json!({
            "name": "tricky",
            "description": "Use: when \"quoted\"\nover two lines",
            "body": "Body text.\n"
        })),
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let created = json(created).await;

    let uri = "/api/skills/tricky/file?path=SKILL.md";
    let first = json(call(&router, Method::GET, uri, None).await).await;
    let second = json(call(&router, Method::GET, uri, None).await).await;
    assert_eq!(first, second);
    assert_eq!(
        first["text"],
        "---\nname: tricky\ndescription: \"Use: when \\\"quoted\\\"\\nover two lines\"\n---\n\nBody text.\n"
    );
    assert_eq!(first["media_type"], "text/markdown");
    assert_eq!(
        created["files"][0]["size"],
        first["text"].as_str().unwrap().len()
    );

    let only = call(
        &router,
        Method::GET,
        "/api/skills/tricky/file?path=references/tools.md",
        None,
    )
    .await;
    assert_eq!(only.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn references_block_deletion_with_a_conflict() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    call(&router, Method::POST, "/api/skills", Some(skill_body())).await;
    call(&router, Method::POST, "/api/agents", Some(agent_body())).await;
    call(&router, Method::POST, "/api/triggers", Some(trigger_body())).await;

    let blocked = call(&router, Method::DELETE, "/api/skills/rust", None).await;
    assert_eq!(blocked.status(), StatusCode::CONFLICT);

    let blocked = call(&router, Method::DELETE, "/api/agents/code-review", None).await;
    assert_eq!(blocked.status(), StatusCode::CONFLICT);

    let triggers = json(call(&router, Method::GET, "/api/triggers", None).await).await;
    let id = triggers[0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        call(
            &router,
            Method::DELETE,
            &format!("/api/triggers/{id}"),
            None
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(&router, Method::DELETE, "/api/agents/code-review", None)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(&router, Method::DELETE, "/api/skills/rust", None)
            .await
            .status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn invalid_definitions_are_rejected() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();

    let missing_skill = call(
        &router,
        Method::POST,
        "/api/agents",
        Some(json!({
            "name": "code-review",
            "description": "d",
            "system_prompt": "p",
            "tools": ["read_file"],
            "skills": ["missing"]
        })),
    )
    .await;
    assert_eq!(missing_skill.status(), StatusCode::BAD_REQUEST);

    let unknown_tool = call(
        &router,
        Method::POST,
        "/api/agents",
        Some(json!({
            "name": "code-review",
            "description": "d",
            "system_prompt": "p",
            "tools": ["shell"],
            "skills": []
        })),
    )
    .await;
    assert_eq!(unknown_tool.status(), StatusCode::BAD_REQUEST);

    call(&router, Method::POST, "/api/skills", Some(skill_body())).await;
    call(&router, Method::POST, "/api/agents", Some(agent_body())).await;

    let unknown_agent = call(
        &router,
        Method::POST,
        "/api/triggers",
        Some(json!({
            "name": "bad",
            "agent": "missing",
            "provider": "forgejo",
            "event": "pull_request",
            "prompt": "review"
        })),
    )
    .await;
    assert_eq!(unknown_agent.status(), StatusCode::BAD_REQUEST);

    let unknown_placeholder = call(
        &router,
        Method::POST,
        "/api/triggers",
        Some(json!({
            "name": "bad",
            "agent": "code-review",
            "provider": "forgejo",
            "event": "pull_request",
            "prompt": "Review {{secret}}"
        })),
    )
    .await;
    assert_eq!(unknown_placeholder.status(), StatusCode::BAD_REQUEST);

    let unknown_event = call(
        &router,
        Method::POST,
        "/api/triggers",
        Some(json!({
            "name": "bad",
            "agent": "code-review",
            "provider": "forgejo",
            "event": "wiki",
            "prompt": "Review"
        })),
    )
    .await;
    assert_eq!(unknown_event.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn management_tools_work_over_mcp() {
    let (server, _dir, _db) = test_server().await;

    let skill = tool(&server, "create_skill", skill_body()).await;
    assert_eq!(skill["isError"], false, "{skill}");
    let agent = tool(&server, "create_agent", agent_body()).await;
    assert_eq!(agent["isError"], false, "{agent}");
    let trigger = tool(&server, "create_trigger", trigger_body()).await;
    assert_eq!(trigger["isError"], false, "{trigger}");

    for (name, arguments) in [
        ("list_agents", json!({})),
        ("get_agent", json!({ "name": "code-review" })),
        ("list_skills", json!({})),
        ("get_skill", json!({ "name": "rust" })),
        ("list_triggers", json!({})),
        ("list_runs", json!({})),
    ] {
        let result = tool(&server, name, arguments).await;
        assert_eq!(result["isError"], false, "{name}: {result}");
    }

    let invalid = tool(
        &server,
        "create_trigger",
        json!({
            "name": "bad",
            "agent": "code-review",
            "provider": "forgejo",
            "event": "pull_request",
            "prompt": "Review {{secret}}"
        }),
    )
    .await;
    assert_eq!(invalid["isError"], true);
}

#[tokio::test]
async fn dispatch_without_a_model_fails_the_delivery() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    call(&router, Method::POST, "/api/skills", Some(skill_body())).await;
    call(&router, Method::POST, "/api/agents", Some(agent_body())).await;
    call(&router, Method::POST, "/api/triggers", Some(trigger_body())).await;

    let event = WebhookEvent {
        provider: Forge::Forgejo,
        kind: WebhookEventKind::PullRequest,
        delivery_id: "delivery-1".to_string(),
        event: "pull_request".to_string(),
        action: "opened".to_string(),
        actor: "alice".to_string(),
        repository: RepoRef {
            owner: "acme".to_string(),
            name: "app-web".to_string(),
            full_name: "acme/app-web".to_string(),
            html_url: String::new(),
        },
        number: Some(7),
        title: Some("Add search".to_string()),
        body: None,
        url: None,
        head_sha: Some("abc123".to_string()),
        base_ref: Some("main".to_string()),
        reference: None,
    };
    let (receipt, duplicate) = server
        .factory
        .receive_webhook(event, "acme", "{}")
        .await
        .expect("delivery is recorded");
    assert!(!duplicate);
    assert_eq!(receipt.status, workbench_core::DeliveryStatus::Failed);
    assert!(
        receipt.reason.unwrap().contains("model is not configured"),
        "unexpected reason"
    );
    assert!(server.factory.list_runs().await.unwrap().is_empty());

    let deliveries = json(call(&router, Method::GET, "/api/deliveries", None).await).await;
    assert_eq!(deliveries[0]["status"], "failed");
}

#[tokio::test]
async fn unknown_management_ids_are_not_found() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    for (method, path) in [
        (Method::GET, "/api/agents/missing"),
        (Method::GET, "/api/skills/missing"),
        (
            Method::GET,
            "/api/triggers/00000000-0000-0000-0000-000000000000",
        ),
        (
            Method::GET,
            "/api/runs/00000000-0000-0000-0000-000000000000",
        ),
    ] {
        assert_eq!(
            call(&router, method, path, None).await.status(),
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
}

#[tokio::test]
async fn runs_are_readable_over_http() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    let event = WebhookEvent {
        provider: Forge::Forgejo,
        kind: WebhookEventKind::PullRequest,
        delivery_id: "delivery-run".to_string(),
        event: "pull_request".to_string(),
        action: "opened".to_string(),
        actor: "alice".to_string(),
        repository: RepoRef {
            owner: "acme".to_string(),
            name: "app-web".to_string(),
            full_name: "acme/app-web".to_string(),
            html_url: String::new(),
        },
        number: Some(7),
        title: Some("Add search".to_string()),
        body: None,
        url: None,
        head_sha: Some("abc123".to_string()),
        base_ref: Some("main".to_string()),
        reference: None,
    };
    let delivery = Delivery::new(&event);
    let event_store = server
        .factory
        .event_store_handle()
        .expect("the server has an event store");
    event_store
        .insert_delivery(delivery.clone(), "{}")
        .await
        .unwrap();
    let run = Run::new(
        delivery.id,
        "code-review",
        "review-prs",
        "acme/app-web",
        Some(7),
        Some("abc123".to_string()),
        "Review acme/app-web #7",
    );
    event_store.insert_run(run.clone()).await.unwrap();

    let listed = json(call(&router, Method::GET, "/api/runs", None).await).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["id"], run.id.to_string());

    let one = call(&router, Method::GET, &format!("/api/runs/{}", run.id), None).await;
    assert_eq!(one.status(), StatusCode::OK);
    let one = json(one).await;
    let schema = workbench_core::api::openapi()["components"]["schemas"]["Run"].clone();
    for key in schema["properties"].as_object().unwrap().keys() {
        assert!(one.get(key).is_some(), "run payload missing {key}");
    }
}
