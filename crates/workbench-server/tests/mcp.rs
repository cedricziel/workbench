mod common;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use std::process::Stdio;
use std::time::Duration;
use tower::ServiceExt;

use common::{customer_server, test_server};
use rmcp::ServerHandler;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;
use workbench_core::store::DecisionDraft;
use workbench_core::{api, Attempt, Counts, PostgresStore, Stage, Store};
use workbench_server::build_info::BuildInfo;
use workbench_server::mcp::{Toolset, WorkbenchHandler};
use workbench_server::Server;

async fn customer_read_fixtures(
    server: &Server,
    db: &workbench_core::test_support::TestDatabase,
    owner: &str,
) -> (Uuid, Uuid, String, Uuid) {
    let org = server
        .factory
        .create_org(Some("Customer Org"), owner, owner)
        .await
        .unwrap();
    let project = server
        .factory
        .create_project(org.id, owner, Some("Customer Project"))
        .await
        .unwrap();
    let contact = server
        .factory
        .create_customer_contact(project.id, Some("Customer".into()), Some("en"))
        .await
        .unwrap();
    let stage = server
        .factory
        .list_stages(project.id)
        .await
        .unwrap()
        .into_iter()
        .find(|stage| !stage.auto_start)
        .unwrap();
    let attempt = Attempt::new(&project, "Customer read fixture");
    let attempt_id = attempt.id;
    let store = PostgresStore::connect(db.url()).await.unwrap();
    store.insert_attempt(attempt).await.unwrap();
    let decision_id = Uuid::new_v4();
    store
        .file_decision(&DecisionDraft {
            id: decision_id,
            project_id: project.id,
            board_stage_id: stage.id,
            question: "Share this detail?".into(),
            kind: "customer-question".into(),
            evidence: json!({"summary": "customer-facing fixture"}),
            attempt_id,
            options: Vec::new(),
            default_applied: None,
            blocking: "informational".into(),
            audience: "customer".into(),
            dedupe_key: format!("question:customer-question:{}", "a".repeat(64)),
            affected_work_item_ids: Vec::new(),
            created_at: workbench_core::domain::now(),
        })
        .await
        .unwrap();
    let (sheet, token) = server
        .factory
        .create_customer_sheet(project.id, contact.id, &[decision_id], None)
        .await
        .unwrap();
    let profile = server
        .factory
        .set_customer_intake_profile(project.id, vec!["email".into()])
        .await
        .unwrap();
    let intake_id = Uuid::new_v4();
    let intake = workbench_core::store::CustomerIntakeSubmission {
        id: intake_id,
        project_id: project.id,
        sheet_id: Some(sheet.id),
        profile_id: profile.id,
        submitted_at: workbench_core::domain::now(),
        content_digest: "bounded-summary-digest".into(),
        header: vec!["email".into()],
        row_count: 1,
    };
    store
        .file_customer_intake(&intake, stage.id, &[])
        .await
        .unwrap();
    (project.id, sheet.id, token.as_str().to_owned(), intake_id)
}

async fn tool_call(server: &Server, name: &str, arguments: Value) -> Value {
    let mut arguments = arguments;
    if matches!(name, "create_project" | "list_projects")
        || (name == "get_project"
            && arguments.get("slug").is_some()
            && arguments.get("org_id").is_none())
    {
        let org_id = match server.factory.list_orgs("local").await.unwrap().first() {
            Some(org) => org.org.id,
            None => {
                server
                    .factory
                    .create_org(Some("Test Org"), "local", "local")
                    .await
                    .unwrap()
                    .id
            }
        };
        arguments
            .as_object_mut()
            .expect("project tool arguments must be an object")
            .entry("org_id")
            .or_insert_with(|| json!(org_id));
    }
    Toolset::new(server.factory.clone())
        .call(name, arguments)
        .await
        .expect("tool should be dispatched")
}

fn payload(result: &Value) -> Value {
    let text = result["content"][0]["text"].as_str().expect("text content");
    serde_json::from_str(text).expect("tool payload is JSON")
}

fn tools_of(catalog: &Value) -> Vec<Value> {
    catalog["tools"].as_array().expect("tools array").clone()
}

#[tokio::test]
async fn tool_inventory_is_project_first() {
    let (server, _dir, _db) = test_server().await;

    let catalog = Toolset::new(server.factory.clone()).tools();
    let tools = tools_of(&catalog);
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 66);
    assert_eq!(
        names,
        [
            "get_health",
            "create_org",
            "list_orgs",
            "get_org",
            "update_org",
            "delete_org",
            "list_members",
            "update_member",
            "remove_member",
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
            "read_skill_file",
            "update_skill",
            "delete_skill",
            "list_triggers",
            "create_trigger",
            "get_trigger",
            "update_trigger",
            "delete_trigger",
            "list_runs",
            "get_run",
            "open_workspace",
            "close_workspace",
            "list_workspace_files",
            "read_workspace_file",
            "write_workspace_file",
            "delete_workspace_file",
            "get_workspace_diff",
            "run_workspace_check",
            "publish_workspace",
            "wait_for_attempt",
            "search_personas",
            "get_discovery",
            "get_decision_inbox",
            "get_workflow_gates",
            "get_decision_history",
            "write_discovery",
            "read_customer_sheet",
            "get_customer_intake",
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
    assert_eq!(required("create_project"), json!(["org_id"]));
    assert_eq!(required("list_projects"), json!(["org_id"]));
    assert!(required("get_project").is_null());
    assert!(required("get_health").is_null());
    assert_eq!(required("read_skill_file"), json!(["name", "path"]));
    assert_eq!(required("open_workspace"), json!(["thread_id"]));
    assert_eq!(required("read_workspace_file"), json!(["id", "path"]));
    assert_eq!(
        required("write_workspace_file"),
        json!(["id", "path", "content"])
    );
    assert_eq!(required("delete_workspace_file"), json!(["id", "path"]));
    assert_eq!(required("get_workspace_diff"), json!(["id"]));
    assert_eq!(required("run_workspace_check"), json!(["id", "check"]));
    assert_eq!(required("publish_workspace"), json!(["id", "title"]));
    assert_eq!(required("get_decision_inbox"), json!(["org_id"]));
    assert_eq!(required("get_workflow_gates"), json!(["project_id"]));
    assert_eq!(
        required("get_decision_history"),
        json!(["org_id", "decision_id"])
    );
    assert_eq!(
        required("read_customer_sheet"),
        json!(["project_id", "sheet_id"])
    );
    assert_eq!(
        required("get_customer_intake"),
        json!(["project_id", "intake_id"])
    );
    let inbox = tools
        .iter()
        .find(|tool| tool["name"] == "get_decision_inbox")
        .unwrap();
    assert_eq!(inbox["title"], "Get decision inbox");
    assert_eq!(inbox["annotations"]["readOnlyHint"], true);
    assert_eq!(inbox["annotations"]["idempotentHint"], true);
    assert_eq!(
        inbox["inputSchema"]["properties"]["org_id"]["format"],
        "uuid"
    );
    let history = tools
        .iter()
        .find(|tool| tool["name"] == "get_decision_history")
        .unwrap();
    assert_eq!(history["title"], "Get decision history");
    assert_eq!(history["annotations"]["readOnlyHint"], true);
    assert_eq!(
        history["inputSchema"]["properties"]["decision_id"]["format"],
        "uuid"
    );
    let approval = Toolset::new(server.factory.clone())
        .call("approve_discovery", json!({ "project_id": Uuid::new_v4() }))
        .await;
    assert_eq!(approval.unwrap_err().0, -32602);
}

#[tokio::test]
async fn list_orgs_returns_membership_role() {
    let (server, _dir, _db) = test_server().await;
    let created = tool_call(&server, "create_org", json!({"name":"Role Org"})).await;
    assert_eq!(created["isError"], false);
    let listed = payload(&tool_call(&server, "list_orgs", json!({})).await);
    let org = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|org| org["name"] == "Role Org")
        .unwrap();
    assert_eq!(org["role"], "owner");
}

#[tokio::test]
async fn decision_reads_hide_foreign_org_data_and_answers_are_not_tools() {
    let (server, _dir, _db) = test_server().await;
    let org = server
        .factory
        .create_org(Some("Private Org"), "owner", "owner")
        .await
        .unwrap();
    let project = server
        .factory
        .create_project(org.id, "owner", Some("Private Project"))
        .await
        .unwrap();
    let stage = server
        .factory
        .list_stages(project.id)
        .await
        .unwrap()
        .into_iter()
        .find(|stage| !stage.auto_start)
        .unwrap();
    let attempt = Attempt::new(&project, "A decision source");
    let attempt_id = attempt.id;
    let store = PostgresStore::connect(_db.url()).await.unwrap();
    store.insert_attempt(attempt).await.unwrap();
    let mut draft = DecisionDraft {
        id: Uuid::new_v4(),
        project_id: project.id,
        board_stage_id: stage.id,
        question: "Should this remain private?".into(),
        kind: "direction".into(),
        evidence: json!({"summary": "private evidence"}),
        attempt_id,
        options: vec![json!({"value": "keep", "label": "Keep"})],
        default_applied: None,
        blocking: "informational".into(),
        audience: "member".into(),
        dedupe_key: format!("question:direction:{}", "a".repeat(64)),
        affected_work_item_ids: Vec::new(),
        created_at: workbench_core::domain::now(),
    };
    store.file_decision(&draft).await.unwrap();
    server
        .factory
        .decision_inbox(org.id, "owner", true)
        .await
        .unwrap();
    draft.evidence = json!({"summary": "new private evidence"});
    store.file_decision(&draft).await.unwrap();

    let member = Toolset::with_actor(
        server.factory.clone(),
        workbench_core::Actor::new("owner", "owner", Vec::new()),
    );
    let result = member
        .call("get_decision_inbox", json!({"org_id": org.id}))
        .await
        .unwrap();
    let inbox = payload(&result);
    assert_eq!(inbox["groups"][0]["decisions"][0]["changed"], true);
    let still_changed = server
        .factory
        .decision_inbox(org.id, "owner", false)
        .await
        .unwrap();
    assert!(still_changed.groups[0].decisions[0].changed);

    let outsider = Toolset::with_actor(
        server.factory.clone(),
        workbench_core::Actor::new("outsider", "outsider", Vec::new()),
    );
    let hidden_gates = outsider
        .call("get_workflow_gates", json!({"project_id":project.id}))
        .await
        .unwrap();
    assert_eq!(hidden_gates["isError"], true);
    assert!(!hidden_gates["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("spec"));

    for (name, args, expected) in [
        (
            "get_decision_inbox",
            json!({"org_id": org.id}),
            "org not found",
        ),
        (
            "get_decision_history",
            json!({"org_id": org.id, "decision_id": draft.id}),
            "work item not found",
        ),
    ] {
        let result = outsider.call(name, args).await.unwrap();
        assert_eq!(result["isError"], true);
        let message = result["content"][0]["text"].as_str().unwrap();
        assert!(message.contains(expected), "{message}");
        assert!(!message.contains("Private Org"), "{message}");
    }

    for name in [
        "answer_decision",
        "answer_decisions",
        "update_workflow_policy",
        "update_project_workflow_gates",
    ] {
        assert_eq!(outsider.call(name, json!({})).await.unwrap_err().0, -32602);
    }
}

#[tokio::test]
async fn customer_sheet_mcp_read_is_project_scoped_and_redacts_link_token() {
    let (server, _dir, db) = customer_server().await;
    let (project_id, sheet_id, token, _) = customer_read_fixtures(&server, &db, "owner").await;
    let (foreign_project_id, foreign_sheet_id, _, _) =
        customer_read_fixtures(&server, &db, "foreign-owner").await;
    let member = Toolset::with_actor(
        server.factory.clone(),
        workbench_core::Actor::new("owner", "owner", Vec::new()),
    );

    let own = member
        .call(
            "read_customer_sheet",
            json!({"project_id": project_id, "sheet_id": sheet_id}),
        )
        .await
        .unwrap();
    assert_eq!(own["isError"], false);
    let own_text = own.to_string();
    assert!(!own_text.contains(&token));
    let sheet = payload(&own);
    assert_eq!(sheet["id"], sheet_id.to_string());

    let foreign = member
        .call(
            "read_customer_sheet",
            json!({"project_id": foreign_project_id, "sheet_id": foreign_sheet_id}),
        )
        .await
        .unwrap();
    assert_eq!(foreign["isError"], true);
    assert!(foreign["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("project not found"));

    let missing = member
        .call(
            "read_customer_sheet",
            json!({"project_id": project_id, "sheet_id": Uuid::new_v4()}),
        )
        .await
        .unwrap();
    assert_eq!(missing["isError"], true);
    assert!(missing["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("customer sheet not found"));
}

#[tokio::test]
async fn customer_intake_mcp_read_is_project_scoped() {
    let (server, _dir, db) = customer_server().await;
    let (project_id, _, token, intake_id) = customer_read_fixtures(&server, &db, "owner").await;
    let (foreign_project_id, _, _, foreign_intake_id) =
        customer_read_fixtures(&server, &db, "foreign-owner").await;
    let member = Toolset::with_actor(
        server.factory.clone(),
        workbench_core::Actor::new("owner", "owner", Vec::new()),
    );

    let own = member
        .call(
            "get_customer_intake",
            json!({"project_id": project_id, "intake_id": intake_id}),
        )
        .await
        .unwrap();
    assert_eq!(own["isError"], false);
    assert!(!own.to_string().contains(&token));
    let intake = payload(&own);
    assert_eq!(intake["id"], intake_id.to_string());
    assert_eq!(intake["header"], json!(["email"]));
    assert_eq!(intake["row_count"], 1);
    assert_eq!(intake["content_digest"], "bounded-summary-digest");
    let foreign = member
        .call(
            "get_customer_intake",
            json!({"project_id": foreign_project_id, "intake_id": foreign_intake_id}),
        )
        .await
        .unwrap();
    assert_eq!(foreign["isError"], true);
    assert!(foreign["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("project not found"));

    let missing = member
        .call(
            "get_customer_intake",
            json!({"project_id": project_id, "intake_id": Uuid::new_v4()}),
        )
        .await
        .unwrap();
    assert_eq!(missing["isError"], true);
    assert!(missing["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("customer intake not found"));
}

#[tokio::test]
async fn discovery_tools_read_search_and_write_atomically() {
    let (server, _dir, _db) = test_server().await;
    let project =
        payload(&tool_call(&server, "create_project", json!({ "name": "Discovery" })).await);
    let project_id = project["id"].as_str().unwrap();
    let persona_id = Uuid::new_v4();
    let result = tool_call(
        &server,
        "write_discovery",
        json!({
            "project_id": project_id,
            "operations": [
                { "type": "create_persona", "arguments": {
                    "id": persona_id, "name": "Cafe Owner", "role": "Owner",
                    "goals": ["serve customers"], "pains": [], "constraints": []
                }},
                { "type": "attach_persona", "arguments": { "persona_id": persona_id } },
                { "type": "create_story", "arguments": {
                    "persona_id": persona_id, "title": "Open early", "as_a": "owner",
                    "i_want": "open early", "so_that": "I can serve commuters",
                    "acceptance_criteria": ["Hours are visible"]
                }}
            ]
        }),
    )
    .await;
    assert_eq!(result["isError"], false);
    let result = payload(&result);
    assert_eq!(result["applied"], 3);
    assert!(!result["digest"].as_str().unwrap().is_empty());

    let read = tool_call(
        &server,
        "get_discovery",
        json!({ "project_id": project_id }),
    )
    .await;
    assert_eq!(read["isError"], false);
    let read = payload(&read);
    assert_eq!(read["roster"].as_array().unwrap().len(), 1);
    assert_eq!(read["stories"].as_array().unwrap().len(), 1);
    assert!(!read["digest"].as_str().unwrap().is_empty());

    let search = tool_call(
        &server,
        "search_personas",
        json!({ "project_id": project_id, "query": "Cafe", "limit": -5 }),
    )
    .await;
    assert_eq!(search["isError"], false);
    assert_eq!(payload(&search).as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn persona_search_is_project_scoped_and_clamps_limits_in_storage() {
    let (server, _dir, _db) = test_server().await;
    let org_a = server
        .factory
        .create_org(Some("Org A"), "owner", "owner")
        .await
        .unwrap();
    let org_b = server
        .factory
        .create_org(Some("Org B"), "owner", "owner")
        .await
        .unwrap();
    let project = server
        .factory
        .create_project(org_a.id, "owner", Some("Org A Project"))
        .await
        .unwrap();

    for index in 1..=50 {
        server
            .factory
            .create_persona(
                org_a.id,
                workbench_core::PersonaContent {
                    name: format!("Matching {index:02}"),
                    role: "shop owner".into(),
                    goals: Vec::new(),
                    pains: Vec::new(),
                    constraints: Vec::new(),
                },
                "owner",
                workbench_core::Origin::Human,
            )
            .await
            .unwrap();
    }
    for name in ["Matching 00 from Org B", "Matching 00x from Org B"] {
        server
            .factory
            .create_persona(
                org_b.id,
                workbench_core::PersonaContent {
                    name: name.into(),
                    role: "shop owner".into(),
                    goals: Vec::new(),
                    pains: Vec::new(),
                    constraints: Vec::new(),
                },
                "owner",
                workbench_core::Origin::Human,
            )
            .await
            .unwrap();
    }

    let tools = Toolset::with_actor(
        server.factory.clone(),
        workbench_core::Actor::new("owner", "owner", Vec::new()),
    );
    for limit in [0, -5] {
        let result = tools
            .call(
                "search_personas",
                json!({ "project_id": project.id, "query": "Matching", "limit": limit }),
            )
            .await
            .unwrap();
        assert_eq!(payload(&result).as_array().unwrap().len(), 1);
    }

    let result = tools
        .call(
            "search_personas",
            json!({ "project_id": project.id, "query": "Matching", "limit": 500 }),
        )
        .await
        .unwrap();
    let payload = payload(&result);
    let personas = payload.as_array().unwrap();
    assert_eq!(personas.len(), 50);
    let org_a_id = org_a.id.to_string();
    assert!(personas
        .iter()
        .all(|persona| persona["org_id"].as_str() == Some(org_a_id.as_str())));
}

#[tokio::test]
async fn discovery_tool_rejects_foreign_projects_and_rolls_back_failed_batches() {
    let (server, _dir, _db) = test_server().await;
    let project =
        payload(&tool_call(&server, "create_project", json!({ "name": "Private" })).await);
    let project_id = project["id"].as_str().unwrap();
    let foreign = Toolset::with_actor(
        server.factory.clone(),
        workbench_core::Actor::new("stranger", "stranger", Vec::new()),
    )
    .call("get_discovery", json!({ "project_id": project_id }))
    .await
    .unwrap();
    assert_eq!(foreign["isError"], true);
    assert!(foreign["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("project not found"));
    let unknown = tool_call(
        &server,
        "get_discovery",
        json!({ "project_id": Uuid::new_v4() }),
    )
    .await;
    assert_eq!(unknown["isError"], true);
    assert!(unknown["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("project not found"));

    let persona_id = Uuid::new_v4();
    let failed = tool_call(
        &server,
        "write_discovery",
        json!({
            "project_id": project_id,
            "operations": [
                { "type": "create_persona", "arguments": {
                    "id": persona_id, "name": "Temporary", "role": "Visitor"
                }},
                { "type": "create_story", "arguments": {
                    "persona_id": Uuid::new_v4(), "title": "Invalid", "as_a": "visitor",
                    "i_want": "browse", "so_that": "I can decide", "acceptance_criteria": ["works"]
                }}
            ]
        }),
    )
    .await;
    assert_eq!(failed["isError"], true);
    assert!(failed["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("operation 1"));
    let search = tool_call(
        &server,
        "search_personas",
        json!({ "project_id": project["id"], "query": "Temporary" }),
    )
    .await;
    assert_eq!(payload(&search).as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn create_project_attaches_an_existing_repository() {
    let (server, dir, _db) = test_server().await;
    let bare = dir.path().join("attached.git");
    let status = std::process::Command::new("git")
        .args([
            "init",
            "--bare",
            "--initial-branch=main",
            bare.to_str().unwrap(),
        ])
        .status()
        .expect("git init");
    assert!(status.success());

    let created = tool_call(
        &server,
        "create_project",
        json!({ "name": "Workbench", "repository_url": bare.to_str().unwrap() }),
    )
    .await;
    assert_eq!(created["isError"], false);
    let project = payload(&created);
    assert_eq!(project["repository_origin"], "attached");
    assert!(project["repository_url"]
        .as_str()
        .unwrap()
        .starts_with("file://"));

    let duplicate = tool_call(
        &server,
        "create_project",
        json!({ "name": "Again", "repository_url": bare.to_str().unwrap() }),
    )
    .await;
    assert_eq!(duplicate["isError"], true);
}

#[tokio::test]
async fn create_and_list_projects() {
    let (server, _dir, _db) = test_server().await;

    let created = tool_call(&server, "create_project", json!({ "name": "Coffee Shop" })).await;
    assert_eq!(created["isError"], false);
    let project = payload(&created);
    assert_eq!(project["slug"], "coffee-shop");
    assert_eq!(project["url"], "/apps/test-org/coffee-shop/");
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

    let project =
        payload(&tool_call(&server, "create_project", json!({"name":"Gate reader"})).await);
    let project_id = Uuid::parse_str(project["id"].as_str().unwrap()).unwrap();
    let mcp_gates = payload(
        &tool_call(
            &server,
            "get_workflow_gates",
            json!({"project_id":project_id}),
        )
        .await,
    );
    let http_gates = server
        .factory
        .workflow_settings_for_subject(project_id, "local")
        .await
        .unwrap();
    assert_eq!(mcp_gates, json!(http_gates));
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
async fn project_tools_reject_non_members_and_ambiguous_project_lookups() {
    let (server, _dir, _db) = test_server().await;
    let org = server
        .factory
        .create_org(Some("Acme"), "owner", "owner")
        .await
        .unwrap();
    let project = server
        .factory
        .create_project(org.id, "owner", Some("notes"))
        .await
        .unwrap();
    let outsider = Toolset::with_actor(
        server.factory.clone(),
        workbench_core::Actor::new("outsider", "outsider", Vec::new()),
    );

    let denied = outsider
        .call("list_projects", json!({"org_id": org.id}))
        .await
        .unwrap();
    assert_eq!(denied["isError"], true);
    let denied_create = outsider
        .call(
            "create_project",
            json!({"org_id": org.id, "name": "private"}),
        )
        .await
        .unwrap();
    assert_eq!(denied_create["isError"], true);

    let ambiguous = tool_call(
        &server,
        "get_project",
        json!({"id": project.id, "org_id": org.id, "slug": project.slug}),
    )
    .await;
    assert_eq!(ambiguous["isError"], true);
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
async fn discovery_reports_the_modern_revision_and_supported_versions() {
    let (server, _dir, _db) = test_server().await;
    let handler = WorkbenchHandler::new(server.factory.clone());

    let info = handler.get_info();
    assert_eq!(info.protocol_version.as_str(), "2026-07-28");
    assert_eq!(info.server_info.name, "workbench");
    assert_eq!(
        info.server_info.version,
        BuildInfo::CURRENT.display_version()
    );
    assert!(info.capabilities.tools.is_some());
    let versions = handler.supported_protocol_versions();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].as_str(), "2026-07-28");
    assert!(handler.get_tool("create_project").is_some());
    assert!(handler.get_tool("submit_request").is_none());

    let instructions = info.instructions.expect("instructions");
    assert_eq!(instructions, workbench_core::skills::guidance().unwrap());
    for needle in [
        "create_project",
        "submit_attempt",
        "wait_for_attempt",
        "skill://workbench-factory/SKILL.md",
    ] {
        assert!(
            instructions.contains(needle),
            "instructions mention {needle}"
        );
    }
    let extension = &serde_json::to_value(&info.capabilities).unwrap()["extensions"]
        ["io.modelcontextprotocol/skills"];
    assert_eq!(extension, &json!({ "directoryRead": true }));

    let unknown = Toolset::new(server.factory.clone())
        .call("submit_request", json!({}))
        .await;
    let (code, message) = unknown.expect_err("unknown tools are protocol errors");
    assert_eq!(code, -32602);
    assert!(message.contains("submit_request"));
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
        .env("WORKBENCH_STDIO_SUBJECT", "stdio-test")
        .env_remove("WORKBENCH_FORGEJO_HOST")
        .env_remove("WORKBENCH_FORGEJO_OWNER")
        .env_remove("WORKBENCH_FORGEJO_REPO_PREFIX")
        .env_remove("WORKBENCH_FORGEJO_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = command.spawn().expect("spawn workbench mcp");
    let mut stdin = child.stdin.take().expect("stdin");
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "0" },
        "io.modelcontextprotocol/clientCapabilities": {}
    });
    let requests = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "server/discover",
            "params": { "_meta": meta }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": { "_meta": meta }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "initialize",
            "params": {
                "protocolVersion": "2026-07-28",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "0" },
                "_meta": meta
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "create_project",
                "arguments": { "name": "Unscoped project" },
                "_meta": meta
            }
        }),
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
    let mut messages: Vec<Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("every stdout line is JSON"))
        .collect();
    // Requests are served concurrently, so replies arrive in completion order.
    messages.sort_by_key(|message| message["id"].as_i64());
    assert_eq!(messages.len(), 4, "notification is not answered");
    assert_eq!(messages[0]["id"], 1);
    assert_eq!(
        messages[0]["result"]["supportedVersions"],
        json!(["2026-07-28"])
    );
    assert_eq!(
        messages[0]["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "workbench"
    );
    assert_eq!(messages[1]["id"], 2);
    assert_eq!(messages[1]["result"]["tools"], api::mcp_tools()["tools"]);
    assert_eq!(
        tools_of(&messages[1]["result"]).len(),
        api::mcp_tools()["tools"].as_array().unwrap().len()
    );
    assert_eq!(messages[2]["id"], 3);
    assert_eq!(messages[2]["error"]["code"], -32601);
    assert_eq!(
        messages[2]["error"]["data"]["supported"],
        json!(["2026-07-28"])
    );
    assert_eq!(messages[3]["id"], 4);
    assert_eq!(messages[3]["result"]["isError"], true);
    assert!(messages[3]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("org_id"));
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
        BuildInfo::CURRENT.health(Counts {
            projects: 1,
            attempts: 0
        })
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
        BuildInfo::CURRENT.health(Counts {
            projects: 0,
            attempts: 0
        })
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
    assert!(listed["structuredContent"].is_array());
    assert_eq!(listed["structuredContent"].as_array().unwrap().len(), 1);

    let invalid = tool_call(&server, "get_project", json!({ "slug": "missing" })).await;
    assert_eq!(invalid["isError"], true);
    assert!(invalid.get("structuredContent").is_none());

    let catalog = Toolset::new(server.factory.clone()).tools();
    let tools = tools_of(&catalog);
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

fn modern_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "0" },
        "io.modelcontextprotocol/clientCapabilities": {}
    })
}

/// Which MCP request headers a test sends alongside the body.
#[derive(Clone, Copy, Debug)]
enum McpHeaders {
    /// Neither `MCP-Protocol-Version` nor `Mcp-Method`.
    None,
    /// `MCP-Protocol-Version` only.
    Version,
    /// `MCP-Protocol-Version`, `Mcp-Method` and, when the message names one, `Mcp-Name`.
    Full,
}

async fn http_post(server: &Server, message: Value) -> (StatusCode, Value) {
    http_post_with(server, message, McpHeaders::Full).await
}

async fn http_post_with(
    server: &Server,
    message: Value,
    headers: McpHeaders,
) -> (StatusCode, Value) {
    let method = message["method"].as_str().unwrap_or_default().to_string();
    let name = message["params"]["name"]
        .as_str()
        .or_else(|| message["params"]["uri"].as_str())
        .or_else(|| message["params"]["taskId"].as_str())
        .unwrap_or_default()
        .to_string();
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::HOST, "workbench.local")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream");
    if !matches!(headers, McpHeaders::None) {
        builder = builder.header("MCP-Protocol-Version", "2026-07-28");
    }
    if matches!(headers, McpHeaders::Full) {
        builder = builder.header("Mcp-Method", method);
        if !name.is_empty() {
            builder = builder.header("Mcp-Name", name);
        }
    }
    let request = builder
        .body(Body::from(message.to_string()))
        .expect("request");
    let response = server.router().oneshot(request).await.unwrap();
    let status = response.status();
    (status, common::json(response).await)
}

#[tokio::test]
async fn initialize_is_answered_with_method_not_found_over_http() {
    let (server, _dir, _db) = test_server().await;
    let expected = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "error": {
            "code": -32601,
            "message": "initialize",
            "data": { "supported": ["2026-07-28"] }
        }
    });
    let initialize = |with_meta: bool| {
        let mut params = json!({
            "protocolVersion": "2026-07-28",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "0" }
        });
        if with_meta {
            params["_meta"] = modern_meta();
        }
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params })
    };

    for headers in [McpHeaders::None, McpHeaders::Version, McpHeaders::Full] {
        let (status, body) = http_post_with(&server, initialize(false), headers).await;
        assert_eq!(status, StatusCode::OK, "no _meta, {headers:?}");
        assert_eq!(body, expected, "no _meta, {headers:?}");

        let (status, body) = http_post_with(&server, initialize(true), headers).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "with _meta, {headers:?}");
        assert_eq!(body, expected, "with _meta, {headers:?}");
    }

    let (status, discovered) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "server/discover",
            "params": { "_meta": modern_meta() }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        discovered["result"]["supportedVersions"],
        json!(["2026-07-28"])
    );
    let (status, listed) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/list",
            "params": { "_meta": modern_meta() }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        tools_of(&listed["result"]).len(),
        api::mcp_tools()["tools"].as_array().unwrap().len()
    );
    assert_eq!(listed["result"]["tools"], api::mcp_tools()["tools"]);
}

#[tokio::test]
async fn http_transport_is_stateless_and_matches_stdio() {
    let (server, _dir, _db) = test_server().await;

    let (status, discovered) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "server/discover",
            "params": { "_meta": modern_meta() }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        discovered["result"]["supportedVersions"],
        json!(["2026-07-28"])
    );
    assert_eq!(
        discovered["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "workbench"
    );

    let (status, listed) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": { "_meta": modern_meta() }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        tools_of(&listed["result"]).len(),
        api::mcp_tools()["tools"].as_array().unwrap().len()
    );
    assert_eq!(listed["result"]["ttlMs"], 300_000);
    assert_eq!(listed["result"]["cacheScope"], "public");
    let catalog = Toolset::new(server.factory.clone()).tools();
    assert_eq!(listed["result"]["tools"], catalog["tools"]);

    let org_id = server
        .factory
        .create_org(Some("HTTP Org"), "local", "local")
        .await
        .unwrap()
        .id;
    let (status, created) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "create_project",
                "arguments": { "org_id": org_id, "name": "HTTP Shop" },
                "_meta": modern_meta()
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["result"]["isError"], false);
    assert_eq!(created["result"]["structuredContent"]["slug"], "http-shop");

    let notification = server
        .router()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/mcp")
                .header(header::HOST, "workbench.local")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ACCEPT, "application/json, text/event-stream")
                .body(Body::from(
                    json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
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
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "server/discover",
                "params": { "_meta": modern_meta() }
            })
            .to_string(),
        ))
        .unwrap();
    let response = server.router().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);

    let get = common::call(&server.router(), Method::GET, "/mcp", None).await;
    assert_eq!(get.status(), StatusCode::METHOD_NOT_ALLOWED);

    let delete = common::call(&server.router(), Method::DELETE, "/mcp", None).await;
    assert_eq!(delete.status(), StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn resources_expose_projects_attempts_and_logs() {
    let (server, _dir, _db) = test_server().await;
    let project =
        payload(&tool_call(&server, "create_project", json!({ "name": "Resources" })).await);
    let slug = project["slug"].as_str().unwrap();
    let org_id = project["org_id"].as_str().unwrap();
    let attempt = payload(
        &tool_call(
            &server,
            "submit_attempt",
            json!({ "project_id": project["id"], "prompt": "resource smoke" }),
        )
        .await,
    );

    let (status, listed) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "resources/list",
            "params": { "_meta": modern_meta() }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let uris: Vec<&str> = listed["result"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|resource| resource["uri"].as_str().unwrap())
        .collect();
    assert!(uris.contains(&"workbench://orgs"), "{uris:?}");
    assert!(
        uris.iter().all(|uri| !uri.contains("skills")),
        "no skills root: {uris:?}"
    );
    assert_eq!(listed["result"]["cacheScope"], "public");

    let (status, templates) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "resources/templates/list",
            "params": { "_meta": modern_meta() }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let templates: Vec<&str> = templates["result"]["resourceTemplates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|template| template["uriTemplate"].as_str().unwrap())
        .collect();
    assert!(
        templates.contains(&"workbench://orgs/{org_id}/projects/{slug}/board"),
        "{templates:?}"
    );
    assert!(
        templates
            .iter()
            .all(|template| !template.contains("skills")),
        "no skills template: {templates:?}"
    );

    let (_, removed) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "resources/read",
            "params": { "uri": "workbench://skills", "_meta": modern_meta() }
        }),
    )
    .await;
    assert_eq!(removed["error"]["code"], -32602);

    let project_uri = format!("workbench://orgs/{org_id}/projects/{slug}");
    let (status, read) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "resources/read",
            "params": { "uri": project_uri, "_meta": modern_meta() }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        read["result"]["contents"][0]["mimeType"],
        "application/json"
    );
    let text = read["result"]["contents"][0]["text"].as_str().unwrap();
    assert_eq!(serde_json::from_str::<Value>(text).unwrap()["slug"], slug);
    assert_eq!(read["result"]["cacheScope"], "private");

    let logs_uri = format!(
        "workbench://attempts/{}/logs",
        attempt["id"].as_str().unwrap()
    );
    let (status, logs) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "resources/read",
            "params": { "uri": logs_uri, "_meta": modern_meta() }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(logs["result"]["contents"][0]["mimeType"], "text/markdown");
    assert!(logs["result"]["contents"][0]["text"]
        .as_str()
        .unwrap()
        .contains("## Logs"));

    let (status, missing) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "resources/read",
            "params": { "uri": format!("workbench://orgs/{org_id}/projects/missing"), "_meta": modern_meta() }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(missing["error"]["code"], -32602);
}

#[tokio::test]
async fn prompts_describe_factory_workflows() {
    let (server, _dir, _db) = test_server().await;

    let (status, listed) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "prompts/list",
            "params": { "_meta": modern_meta() }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let names: Vec<&str> = listed["result"]["prompts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|prompt| prompt["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "ship_feature",
            "fix_failed_attempt",
            "triage_board",
            "review_deployment"
        ]
    );

    let (status, prompt) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "prompts/get",
            "params": {
                "name": "ship_feature",
                "arguments": { "description": "add a contact page", "project_slug": "shop", "org_id": Uuid::new_v4().to_string() },
                "_meta": modern_meta()
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let text = prompt["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(text.contains("add a contact page"), "{text}");
    assert!(text.contains("workbench://orgs/"), "{text}");
    assert_eq!(
        prompt["result"]["description"],
        "Ship a feature through the factory"
    );

    let attempt_id = Uuid::new_v4().to_string();
    for (name, arguments, skill) in [
        (
            "ship_feature",
            json!({ "description": "x" }),
            "shipping-attempts",
        ),
        (
            "fix_failed_attempt",
            json!({ "attempt_id": attempt_id }),
            "diagnosing-failures",
        ),
        (
            "triage_board",
            json!({ "org_id": Uuid::new_v4().to_string(), "project_slug": "shop" }),
            "working-the-board",
        ),
        (
            "review_deployment",
            json!({ "org_id": Uuid::new_v4().to_string(), "project_slug": "shop" }),
            "shipping-attempts",
        ),
    ] {
        let (_, prompt) = http_post(
            &server,
            json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "prompts/get",
                "params": { "name": name, "arguments": arguments, "_meta": modern_meta() }
            }),
        )
        .await;
        let text = prompt["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: {prompt}"));
        assert!(text.contains(&format!("`{skill}`")), "{name}: {text}");
        assert!(
            text.contains(&format!("skill://{skill}/SKILL.md")),
            "{name}: {text}"
        );
    }

    let (status, missing) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "prompts/get",
            "params": {
                "name": "ship_feature",
                "arguments": {},
                "_meta": modern_meta()
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(missing["error"]["code"], -32602);

    let (status, unknown) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "prompts/get",
            "params": {
                "name": "missing",
                "arguments": {},
                "_meta": modern_meta()
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unknown["error"]["code"], -32602);
}

fn task_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "0" },
        "io.modelcontextprotocol/clientCapabilities": {
            "extensions": { "io.modelcontextprotocol/tasks": {} }
        }
    })
}

#[tokio::test]
async fn submit_attempt_becomes_a_pollable_task() {
    let (server, _dir, _db) = test_server().await;
    let project = payload(&tool_call(&server, "create_project", json!({ "name": "Tasks" })).await);

    let (status, created) = http_post(
        &server,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "submit_attempt",
                "arguments": { "project_id": project["id"], "prompt": "task smoke" },
                "_meta": task_meta()
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["result"]["resultType"], "task");
    let task_id = created["result"]["taskId"].as_str().unwrap().to_string();

    let mut task = Value::Null;
    for _ in 0..50 {
        let (status, polled) = http_post(
            &server,
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tasks/get",
                "params": { "taskId": task_id, "_meta": task_meta() }
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{polled}");
        task = polled["result"].clone();
        if matches!(
            task["status"].as_str(),
            Some("completed" | "failed" | "cancelled")
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(task["status"], "completed", "{task}");
    assert_eq!(task["result"]["structuredContent"]["stage"], "deployed");
    assert_eq!(task["taskId"], task_id);
}

#[tokio::test]
async fn get_health_matches_the_http_health_body() {
    let (server, _dir, _db) = test_server().await;

    let http =
        common::json(common::call(&server.router(), Method::GET, "/api/health", None).await).await;
    let mcp = payload(&tool_call(&server, "get_health", json!({})).await);
    assert_eq!(mcp, http);
    assert_eq!(mcp["commit"], BuildInfo::CURRENT.commit);
}

#[tokio::test]
async fn server_card_and_catalog_are_public_and_cacheable() {
    let (server, _dir, _db) = test_server().await;

    let request = Request::builder()
        .method(Method::GET)
        .uri("/mcp/server-card")
        .header(header::HOST, "workbench.local")
        .header("x-forwarded-proto", "https")
        .body(Body::empty())
        .unwrap();
    let response = server.router().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/mcp-server-card+json"
    );
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .unwrap(),
        "*"
    );
    let etag = response
        .headers()
        .get(header::ETAG)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let card = common::json(response).await;
    assert_eq!(card["name"], "org.58lab/workbench");
    assert_eq!(card["version"], BuildInfo::CURRENT.display_version());
    assert_eq!(etag, BuildInfo::CURRENT.etag());
    assert_eq!(card["remotes"][0]["url"], "https://workbench.local/mcp");
    assert_eq!(
        card["remotes"][0]["supportedProtocolVersions"],
        json!(["2026-07-28"])
    );

    let request = Request::builder()
        .method(Method::GET)
        .uri("/mcp/server-card")
        .header(header::HOST, "workbench.local")
        .header(header::IF_NONE_MATCH, etag)
        .body(Body::empty())
        .unwrap();
    let response = server.router().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);

    let request = Request::builder()
        .method(Method::GET)
        .uri("/.well-known/ai-catalog.json")
        .header(header::HOST, "workbench.local")
        .body(Body::empty())
        .unwrap();
    let response = server.router().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let catalog = common::json(response).await;
    assert_eq!(catalog["specVersion"], "1.0");
    assert_eq!(
        catalog["entries"][0]["url"],
        "https://workbench.local/mcp/server-card"
    );
}

async fn mcp_request(server: &Server, method: &str, params: Value) -> Value {
    let mut params = params;
    params["_meta"] = modern_meta();
    let (status, body) = http_post(
        server,
        json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{method}: {body}");
    body
}

fn skills_in(listed: &Value) -> Vec<rmcp::model::Skill> {
    serde_json::from_value(listed["result"]["skills"].clone())
        .unwrap_or_else(|err| panic!("skills parse: {err}: {listed}"))
}

fn manifest(skill: &rmcp::model::Skill) -> &[rmcp::model::SkillResource] {
    match &skill.resources {
        rmcp::model::SkillResources::Files(files) => files,
        _ => panic!("{} has no static manifest", skill.uri),
    }
}

#[tokio::test]
async fn skills_list_starts_with_the_factory_skill_and_stored_skills_follow() {
    let (server, _dir, _db) = test_server().await;
    let created = tool_call(
        &server,
        "create_skill",
        json!({ "name": "rust", "description": "Rust review: be strict", "body": "Prefer small functions." }),
    )
    .await;
    assert_eq!(created["isError"], false);

    let listed = mcp_request(&server, "skills/list", json!({})).await;
    assert_eq!(listed["result"]["cacheScope"], "private");
    assert!(listed["result"]["ttlMs"].is_u64(), "{listed}");

    let skills = skills_in(&listed);
    let uris: Vec<&str> = skills.iter().map(|skill| skill.uri.as_str()).collect();
    assert_eq!(uris[0], "skill://workbench-factory/SKILL.md");
    assert_eq!(uris.last(), Some(&"skill://rust/SKILL.md"), "{uris:?}");
    assert_eq!(uris.len(), 7, "six built-ins and one stored skill");

    let stored = skills.last().unwrap();
    assert_eq!(stored.frontmatter.description, "Rust review: be strict");
    let files = manifest(stored);
    assert_eq!(files.len(), 1);
    let md = server
        .factory
        .read_skill_file("rust", "SKILL.md")
        .await
        .unwrap();
    files[0].verify(md.text.as_bytes()).unwrap();
}

#[tokio::test]
async fn every_built_in_skill_passes_sep_2640_validation() {
    for skill in workbench_core::skills::builtin_skills() {
        let entry = rmcp::model::Skill::new(
            format!("skill://{}/SKILL.md", skill.name),
            rmcp::model::SkillFrontmatter::new(&skill.name, &skill.description),
            rmcp::model::SkillResources::Files(
                skill
                    .files
                    .iter()
                    .map(|file| {
                        rmcp::model::SkillResource::new(
                            format!("skill://{}/{}", skill.name, file.path),
                            &file.digest,
                            file.size as u64,
                        )
                    })
                    .collect(),
            ),
        );
        entry
            .validate()
            .unwrap_or_else(|err| panic!("{}: {err}", skill.name));
    }
}

#[tokio::test]
async fn skills_get_and_reads_agree_with_the_manifest() {
    let (server, _dir, _db) = test_server().await;

    let got = mcp_request(
        &server,
        "skills/get",
        json!({ "uri": "skill://workbench-factory/SKILL.md" }),
    )
    .await;
    assert_eq!(got["result"]["cacheScope"], "private");
    assert!(got["result"]["ttlMs"].is_u64(), "{got}");
    let skill: rmcp::model::Skill =
        serde_json::from_value(got["result"]["skill"].clone()).expect("skill");
    skill.validate().expect("valid skill");
    assert_eq!(skill.frontmatter.name, "workbench-factory");
    let built_in = workbench_core::skills::builtin_skill("workbench-factory").unwrap();
    assert_eq!(skill.frontmatter.description, built_in.description);

    let files = manifest(&skill);
    assert_eq!(files[0].uri, "skill://workbench-factory/SKILL.md");
    for file in files {
        let read = mcp_request(&server, "resources/read", json!({ "uri": file.uri })).await;
        let content = &read["result"]["contents"][0];
        let text = content["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{}: {read}", file.uri));
        file.verify(text.as_bytes())
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(content["uri"], file.uri.as_str());
        let path = file.uri.strip_prefix("skill://workbench-factory/").unwrap();
        let expected = server
            .factory
            .read_skill_file("workbench-factory", path)
            .await
            .unwrap();
        assert_eq!(content["mimeType"], expected.media_type, "{}", file.uri);
        assert_eq!(text, expected.text);
        assert_eq!(read["result"]["cacheScope"], "private");
        assert!(read["result"]["ttlMs"].is_u64(), "{read}");
    }
    assert!(files
        .iter()
        .any(|file| file.uri == "skill://workbench-factory/references/tools.md"));
}

#[tokio::test]
async fn skill_directories_list_files_and_subdirectories() {
    let (server, _dir, _db) = test_server().await;

    let listed = mcp_request(
        &server,
        "resources/directory/read",
        json!({ "uri": "skill://workbench-factory/" }),
    )
    .await;
    let children = listed["result"]["resources"].as_array().expect("resources");
    let find = |uri: &str| children.iter().find(|child| child["uri"] == uri);
    assert_eq!(
        find("skill://workbench-factory/SKILL.md").unwrap()["mimeType"],
        "text/markdown"
    );
    assert_eq!(
        find("skill://workbench-factory/references/").unwrap()["mimeType"],
        "inode/directory"
    );
    assert!(
        find("skill://workbench-factory/references/tools.md").is_none(),
        "only direct children: {children:?}"
    );

    let nested = mcp_request(
        &server,
        "resources/directory/read",
        json!({ "uri": "skill://workbench-factory/references/" }),
    )
    .await;
    let nested = nested["result"]["resources"].as_array().expect("resources");
    let tools = nested
        .iter()
        .find(|child| child["uri"] == "skill://workbench-factory/references/tools.md")
        .expect("generated tools.md is listed");
    let file = workbench_core::skills::builtin_skill("workbench-factory")
        .unwrap()
        .files
        .into_iter()
        .find(|file| file.path == "references/tools.md")
        .unwrap();
    assert_eq!(tools["size"], file.size);

    for uri in ["skill://missing/", "skill://workbench-factory/missing/"] {
        let missing = mcp_request(&server, "resources/directory/read", json!({ "uri": uri })).await;
        assert_eq!(missing["error"]["code"], -32602, "{uri}: {missing}");
    }
}

#[tokio::test]
async fn unknown_skills_and_files_are_invalid_params() {
    let (server, _dir, _db) = test_server().await;

    let got = mcp_request(
        &server,
        "skills/get",
        json!({ "uri": "skill://missing/SKILL.md" }),
    )
    .await;
    assert_eq!(got["error"]["code"], -32602, "{got}");

    for uri in [
        "skill://missing/SKILL.md",
        "skill://workbench-factory/missing.md",
        "skill://workbench-factory/../changing-code/SKILL.md",
    ] {
        let read = mcp_request(&server, "resources/read", json!({ "uri": uri })).await;
        assert_eq!(read["error"]["code"], -32602, "{uri}: {read}");
    }
}
