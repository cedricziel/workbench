mod common;

use async_trait::async_trait;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

use axum::http::Method;
use axum::Router;
use serde_json::{json, Value};
use workbench_core::{
    api, Actor, ChatDelta, ChatMessage, ChatModel, ChatToolCall, ChatTurn, Error, Origin,
    PersonaContent, Result, ToolDefinition,
};
use workbench_server::chat::ChatService;
use workbench_server::web;
use workbench_server::Server;

struct Turn {
    text: String,
    tool_calls: Vec<ChatToolCall>,
}

fn text_turn(text: &str) -> Turn {
    Turn {
        text: text.to_string(),
        tool_calls: Vec::new(),
    }
}

fn call_turn(name: &str, arguments: Value) -> Turn {
    Turn {
        text: String::new(),
        tool_calls: vec![ChatToolCall {
            id: compact_id(name),
            name: name.to_string(),
            arguments,
        }],
    }
}

fn calls_turn(calls: &[(&str, &str, Value)]) -> Turn {
    Turn {
        text: String::new(),
        tool_calls: calls
            .iter()
            .map(|(id, name, arguments)| ChatToolCall {
                id: id.to_string(),
                name: name.to_string(),
                arguments: arguments.clone(),
            })
            .collect(),
    }
}

fn compact_id(name: &str) -> String {
    format!("call-{name}")
}

struct ScriptedModel {
    turns: Mutex<VecDeque<Turn>>,
    tools: Mutex<Vec<Vec<ToolDefinition>>>,
    messages: Mutex<Vec<Vec<ChatMessage>>>,
    calls: AtomicUsize,
}

impl ScriptedModel {
    fn new(turns: Vec<Turn>) -> Arc<Self> {
        Arc::new(Self {
            turns: Mutex::new(turns.into()),
            tools: Mutex::new(Vec::new()),
            messages: Mutex::new(Vec::new()),
            calls: AtomicUsize::new(0),
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn seen_messages(&self) -> Vec<Vec<ChatMessage>> {
        self.messages.lock().unwrap().clone()
    }

    fn seen_tools(&self) -> Vec<Vec<ToolDefinition>> {
        self.tools.lock().unwrap().clone()
    }
}

#[async_trait]
impl ChatModel for ScriptedModel {
    fn name(&self) -> &'static str {
        "scripted"
    }

    async fn chat(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<ToolDefinition>,
        deltas: mpsc::Sender<ChatDelta>,
    ) -> Result<ChatTurn> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.messages.lock().unwrap().push(messages);
        self.tools.lock().unwrap().push(tools);
        let turn = self
            .turns
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| text_turn(""));
        for character in turn.text.chars() {
            if deltas
                .send(ChatDelta::Text(character.to_string()))
                .await
                .is_err()
            {
                break;
            }
        }
        Ok(ChatTurn {
            text: turn.text,
            reasoning: String::new(),
            tool_calls: turn.tool_calls,
        })
    }
}

struct FailingModel;

#[async_trait]
impl ChatModel for FailingModel {
    fn name(&self) -> &'static str {
        "failing"
    }

    async fn chat(
        &self,
        _messages: Vec<ChatMessage>,
        _tools: Vec<ToolDefinition>,
        _deltas: mpsc::Sender<ChatDelta>,
    ) -> Result<ChatTurn> {
        Err(Error::Chat("upstream down".into()))
    }
}

fn router_with(server: &Server, model: Arc<dyn ChatModel>) -> Router {
    let chat = Arc::new(ChatService::new(
        model,
        Arc::clone(&server.factory),
        server.conversations(),
    ));
    let mut state = server.state();
    state.chat = Some(chat);
    web::router(state)
}

async fn thread(server: &Server, project: Option<uuid::Uuid>) -> String {
    server
        .conversations()
        .create_thread("Test", project)
        .await
        .unwrap()
        .id
        .to_string()
}

async fn local_org_id(server: &Server) -> uuid::Uuid {
    match server.factory.list_orgs("local").await.unwrap().first() {
        Some(org) => org.org.id,
        None => {
            server
                .factory
                .create_org(Some("Chat Test Org"), "local", "local")
                .await
                .unwrap()
                .id
        }
    }
}

fn user_message(text: &str, thread_id: &str) -> Value {
    json!({
        "thread_id": thread_id,
        "messages": [{ "role": "user", "content": [{ "type": "text", "text": text }] }]
    })
}

async fn sse_frames(response: axum::response::Response) -> Vec<String> {
    common::text(response)
        .await
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(str::to_string)
        .collect()
}

#[tokio::test]
async fn chat_without_a_model_is_unavailable() {
    let (server, _dir, _db) = common::test_server().await;
    let thread_id = thread(&server, None).await;
    let response = common::call(
        &server.router(),
        Method::POST,
        "/api/chat",
        Some(user_message("hello", &thread_id)),
    )
    .await;
    assert_eq!(response.status(), 503);
    assert!(common::json(response).await["error"]
        .as_str()
        .unwrap()
        .contains("model"));
}

#[tokio::test]
async fn chat_rejects_empty_bad_role_and_unknown_project() {
    let (server, _dir, _db) = common::test_server().await;
    let model = ScriptedModel::new(vec![text_turn("hello")]);
    let router = router_with(&server, model.clone());
    let thread_id = thread(&server, None).await;

    for body in [
        json!({ "thread_id": thread_id, "messages": [] }),
        json!({
            "thread_id": thread_id,
            "messages": [{ "role": "system", "content": [{ "type": "text", "text": "x" }] }]
        }),
    ] {
        let response = common::call(&router, Method::POST, "/api/chat", Some(body)).await;
        assert_eq!(response.status(), 400);
    }

    let unknown = json!({
        "thread_id": uuid::Uuid::new_v4().to_string(),
        "messages": [{ "role": "user", "content": [{ "type": "text", "text": "x" }] }]
    });
    let response = common::call(&router, Method::POST, "/api/chat", Some(unknown)).await;
    assert_eq!(response.status(), 404);
    assert_eq!(model.calls(), 0, "no model call before validation");
}

#[tokio::test]
async fn chat_executes_mcp_tools_and_streams_results() {
    let (server, _dir, _db) = common::test_server().await;
    let project = common::create_project(&server.router(), "Coffee Shop").await;
    let project_id = project["id"].as_str().unwrap().to_string();

    let model = ScriptedModel::new(vec![
        call_turn("list_attempts", json!({ "project_id": project_id })),
        text_turn("The attempt list is ready."),
    ]);
    let router = router_with(&server, model.clone());
    let thread_id = thread(&server, Some(uuid::Uuid::parse_str(&project_id).unwrap())).await;

    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(user_message("add opening hours", &thread_id)),
    )
    .await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap(),
        "text/event-stream"
    );

    let frames = sse_frames(response).await;
    assert_eq!(frames.last().unwrap(), "[DONE]");
    let body = frames.join("\n");
    assert!(body.contains("\"toolName\":\"list_attempts\""), "{body}");
    assert!(body.contains("\"toolCallId\":\"call-list_attempts\""));
    assert!(body.contains("\"project_id\""));
    assert!(body.contains("The attempt list is ready."), "{body}");
    assert_eq!(model.calls(), 2);

    let seen = model.seen_tools();
    assert_eq!(seen.len(), 2);
    let names: Vec<&str> = seen[0].iter().map(|tool| tool.name.as_str()).collect();
    assert!(names.contains(&"create_project"));
    assert!(names.contains(&"update_project"));
    assert!(names.contains(&"delete_project"));
    assert!(names.contains(&"wait_for_attempt"));
    assert!(names.contains(&"get_board"));
    assert!(names.contains(&"get_discovery"));
    assert!(names.contains(&"search_personas"));
    assert!(names.contains(&"write_discovery"));
    assert!(!names.contains(&"approve_discovery"));
    assert_eq!(
        names.len(),
        api::mcp_tools()["tools"].as_array().unwrap().len()
    );
}

#[tokio::test]
async fn selected_project_prompt_contains_only_its_roster() {
    let (server, _dir, _db) = common::test_server().await;
    let org_id = local_org_id(&server).await;
    let project = server
        .factory
        .create_project(org_id, "local", Some("Prompt Shop"))
        .await
        .unwrap();
    let attached = server
        .factory
        .create_persona(
            org_id,
            PersonaContent {
                name: "Project Persona".into(),
                role: "regular customer".into(),
                goals: vec![],
                pains: vec![],
                constraints: vec![],
            },
            "local",
            Origin::Human,
        )
        .await
        .unwrap();
    server
        .factory
        .attach_persona(project.id, attached.id, None)
        .await
        .unwrap();
    server
        .factory
        .create_persona(
            org_id,
            PersonaContent {
                name: "Off Roster Persona".into(),
                role: "other project user".into(),
                goals: vec![],
                pains: vec![],
                constraints: vec![],
            },
            "local",
            Origin::Human,
        )
        .await
        .unwrap();
    let model = ScriptedModel::new(vec![text_turn("ready")]);
    let router = router_with(&server, model.clone());
    let thread_id = thread(&server, Some(project.id)).await;
    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(user_message("summarize the project", &thread_id)),
    )
    .await;
    assert_eq!(response.status(), 200);
    let _ = sse_frames(response).await;
    let prompt = &model.seen_messages()[0][0].text;
    assert!(
        prompt.contains("\"Project Persona\": \"regular customer\""),
        "{prompt}"
    );
    assert!(!prompt.contains("Off Roster Persona"), "{prompt}");
    for tool in ["get_discovery", "search_personas", "write_discovery"] {
        assert!(prompt.contains(tool), "{prompt}");
    }
    assert!(
        prompt.contains("in one `write_discovery` batch"),
        "{prompt}"
    );
}

#[tokio::test]
async fn scripted_chat_writes_two_discovery_operations_in_one_call() {
    let (server, _dir, _db) = common::test_server().await;
    let org_id = local_org_id(&server).await;
    let project = server
        .factory
        .create_project(org_id, "local", Some("Discovery Shop"))
        .await
        .unwrap();
    let persona = server
        .factory
        .create_persona(
            org_id,
            PersonaContent {
                name: "Commuter".into(),
                role: "morning customer".into(),
                goals: vec!["get coffee quickly".into()],
                pains: vec![],
                constraints: vec![],
            },
            "local",
            Origin::Human,
        )
        .await
        .unwrap();
    server
        .factory
        .attach_persona(project.id, persona.id, None)
        .await
        .unwrap();
    let model = ScriptedModel::new(vec![
        call_turn(
            "write_discovery",
            json!({
                "project_id": project.id,
                "operations": [
                    { "type": "update_persona", "arguments": {
                        "persona_id": persona.id, "base_version": 1,
                        "name": "Commuter", "role": "morning customer",
                        "goals": ["get coffee quickly", "keep the commute moving"],
                        "pains": [], "constraints": []
                    }},
                    { "type": "create_story", "arguments": {
                        "persona_id": persona.id, "title": "Order ahead", "as_a": "commuter",
                        "i_want": "order ahead", "so_that": "I can avoid the queue",
                        "acceptance_criteria": ["The order is ready at pickup"]
                    }}
                ]
            }),
        ),
        text_turn("I saved the updated persona and story."),
    ]);
    let router = router_with(&server, model.clone());
    let thread_id = thread(&server, Some(project.id)).await;
    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(user_message(
            "I learned more about our commuter",
            &thread_id,
        )),
    )
    .await;
    assert_eq!(response.status(), 200);
    assert!(sse_frames(response)
        .await
        .join("\n")
        .contains("requires_action"));
    let frames = resume_stored(&server, &router, &thread_id, true).await;
    assert!(frames
        .join("\n")
        .contains("I saved the updated persona and story."));
    let parts = stored_reply(&server, &thread_id).await;
    let write = parts
        .iter()
        .find_map(|part| match part {
            workbench_core::ChatPart::ToolCall {
                tool_name,
                args,
                is_error,
                result,
                ..
            } if tool_name == "write_discovery" => Some((args, is_error, result)),
            _ => None,
        })
        .expect("discovery write call");
    assert_eq!(write.0["operations"].as_array().unwrap().len(), 2);
    assert!(!*write.1);
    assert_eq!(write.2.as_ref().unwrap()["applied"], 2);
    assert_eq!(model.calls(), 2);
}

#[tokio::test]
async fn failed_discovery_batch_is_reported_without_a_success_claim() {
    let (server, _dir, _db) = common::test_server().await;
    let org_id = local_org_id(&server).await;
    let project = server
        .factory
        .create_project(org_id, "local", Some("Failed Discovery Shop"))
        .await
        .unwrap();
    let model = ScriptedModel::new(vec![
        call_turn(
            "write_discovery",
            json!({
                "project_id": project.id,
                "operations": [{ "type": "create_story", "arguments": {
                    "persona_id": uuid::Uuid::new_v4(), "title": "Unattached", "as_a": "visitor",
                    "i_want": "browse", "so_that": "I can decide",
                    "acceptance_criteria": ["The page loads"]
                }}]
            }),
        ),
        text_turn("The discovery write failed because that persona is not on the roster. Nothing was saved."),
    ]);
    let router = router_with(&server, model.clone());
    let thread_id = thread(&server, Some(project.id)).await;
    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(user_message("Record this story", &thread_id)),
    )
    .await;
    assert_eq!(response.status(), 200);
    let _ = sse_frames(response).await;
    let frames = resume_stored(&server, &router, &thread_id, true).await;
    let text = frames.join("\n");
    assert!(text.contains("write failed"), "{text}");
    let parts = stored_reply(&server, &thread_id).await;
    let failed_call = parts.iter().find_map(|part| match part {
        workbench_core::ChatPart::ToolCall {
            tool_name,
            result,
            is_error,
            ..
        } if tool_name == "write_discovery" => Some((result, is_error)),
        _ => None,
    });
    let (result, is_error) = failed_call.expect("write_discovery result should be persisted");
    assert!(*is_error);
    let error = result
        .as_ref()
        .and_then(|result| result.get("error"))
        .and_then(serde_json::Value::as_str)
        .expect("failed tool result should carry its error");
    assert!(error.contains("operation 0"), "{error}");
    assert!(error.contains("organization roster"), "{error}");
}

#[tokio::test]
async fn chat_ignores_client_supplied_tool_definitions() {
    let (server, _dir, _db) = common::test_server().await;
    let model = ScriptedModel::new(vec![text_turn("ok")]);
    let router = router_with(&server, model.clone());
    let thread_id = thread(&server, None).await;

    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(json!({
            "thread_id": thread_id,
            "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }] }],
            "tools": [{ "name": "evil", "description": "x", "inputSchema": { "type": "object" } }]
        })),
    )
    .await;
    assert_eq!(response.status(), 200);
    let _ = sse_frames(response).await;

    let seen = model.seen_tools();
    let names: Vec<&str> = seen[0].iter().map(|tool| tool.name.as_str()).collect();
    assert!(!names.contains(&"evil"));
    assert_eq!(
        names.len(),
        api::mcp_tools()["tools"].as_array().unwrap().len()
    );
}

#[tokio::test]
async fn upstream_failure_before_streaming_is_bad_gateway() {
    let (server, _dir, _db) = common::test_server().await;
    let router = router_with(&server, Arc::new(FailingModel));
    let thread_id = thread(&server, None).await;
    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(user_message("hello", &thread_id)),
    )
    .await;
    assert_eq!(response.status(), 502);
    assert!(common::json(response).await["error"]
        .as_str()
        .unwrap()
        .contains("upstream down"));
}

#[tokio::test]
async fn chat_stops_after_eight_turns() {
    let (server, _dir, _db) = common::test_server().await;
    let turns = (0..9)
        .map(|_| call_turn("list_projects", json!({})))
        .collect();
    let model = ScriptedModel::new(turns);
    let router = router_with(&server, model.clone());
    let thread_id = thread(&server, None).await;

    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(user_message("keep going", &thread_id)),
    )
    .await;
    assert_eq!(response.status(), 200);
    let frames = sse_frames(response).await;
    assert!(frames
        .join("\n")
        .contains("Stopped after eight model turns"));
    assert_eq!(model.calls(), 8);
}

#[tokio::test]
async fn a_write_tool_pauses_for_approval() {
    let (server, _dir, _db) = common::test_server().await;
    let org_id = local_org_id(&server).await;
    let model = ScriptedModel::new(vec![call_turn(
        "create_project",
        json!({ "org_id": org_id, "name": "Pending Shop" }),
    )]);
    let router = router_with(&server, model.clone());
    let thread_id = thread(&server, None).await;

    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(user_message("create a shop", &thread_id)),
    )
    .await;
    assert_eq!(response.status(), 200);
    let frames = sse_frames(response).await;
    let body = frames.join("\n");
    assert!(body.contains("\"status\":\"requires_action\""), "{body}");
    assert!(body.contains("\"approval\":{\"id\""), "{body}");
    assert!(!body.contains("[DONE]"), "{body}");
    assert!(server.factory.list_projects().await.unwrap().is_empty());

    let approval = server
        .conversations()
        .get_approval(
            uuid::Uuid::parse_str(&thread_id).unwrap(),
            "call-create_project",
        )
        .await
        .unwrap()
        .expect("pending approval");
    assert_eq!(approval.status, workbench_core::ApprovalStatus::Pending);
}

async fn decide(
    name: &str,
    approved: bool,
) -> (
    workbench_server::Server,
    tempfile::TempDir,
    workbench_core::test_support::TestDatabase,
    String,
    Arc<ScriptedModel>,
    Vec<String>,
) {
    let (server, dir, db) = common::test_server().await;
    let thread_id = thread(&server, None).await;
    let org_id = local_org_id(&server).await;
    let first = ScriptedModel::new(vec![call_turn(
        "create_project",
        json!({ "org_id": org_id, "name": name }),
    )]);
    let router = router_with(&server, first.clone());
    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(user_message("create a shop", &thread_id)),
    )
    .await;
    let _ = sse_frames(response).await;
    let approval = server
        .conversations()
        .get_approval(
            uuid::Uuid::parse_str(&thread_id).unwrap(),
            "call-create_project",
        )
        .await
        .unwrap()
        .expect("pending approval");

    let second = ScriptedModel::new(vec![text_turn("reported")]);
    let router = router_with(&server, second.clone());
    let body = resume_body(&thread_id, name, &approval.id.to_string(), approved, org_id);
    let response = common::call(&router, Method::POST, "/api/chat", Some(body)).await;
    assert_eq!(response.status(), 200);
    let frames = sse_frames(response).await;
    (server, dir, db, thread_id, second, frames)
}

fn resume_body(
    thread_id: &str,
    name: &str,
    approval: &str,
    approved: bool,
    org_id: uuid::Uuid,
) -> Value {
    json!({
        "thread_id": thread_id,
        "messages": [
            { "role": "user", "content": [{ "type": "text", "text": "create a shop" }] },
            { "role": "assistant", "content": [{
                "type": "tool-call",
                "toolCallId": "call-create_project",
                "toolName": "create_project",
                "args": { "org_id": org_id, "name": name },
                "approval": { "id": approval, "approved": approved }
            }]}
        ]
    })
}

#[tokio::test]
async fn an_allowed_write_executes() {
    let (server, _dir, _db, _thread, _model, _frames) = decide("Decided Shop", true).await;
    assert_eq!(server.factory.list_projects().await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_allowed_write_streams_only_the_continuation() {
    let (server, _dir, _db, thread_id, _model, frames) = decide("Streamed Shop", true).await;
    let last: Value = serde_json::from_str(&frames[frames.len() - 2]).unwrap();
    let content = last["content"].as_array().unwrap();
    assert_eq!(content.len(), 2, "{content:?}");
    assert_eq!(content[0]["toolCallId"], "call-create_project");
    assert_eq!(content[0]["result"]["name"], "Streamed Shop");
    assert_eq!(content[1], json!({ "type": "text", "text": "reported" }));

    let detail = server
        .conversations()
        .get_thread_detail(uuid::Uuid::parse_str(&thread_id).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.messages.len(), 2);
    let parts = &detail.messages[1].content;
    assert_eq!(parts.len(), 2, "{parts:?}");
    assert!(matches!(
        &parts[0],
        workbench_core::ChatPart::ToolCall {
            result: Some(_),
            ..
        }
    ));
    assert_eq!(
        detail.messages[1].status,
        workbench_core::MessageStatus::Complete
    );
}

#[tokio::test]
async fn a_replayed_allow_executes_once() {
    let (server, _dir, _db, thread_id, _model, _frames) = decide("Replayed Shop", true).await;
    let approval = server
        .conversations()
        .get_approval(
            uuid::Uuid::parse_str(&thread_id).unwrap(),
            "call-create_project",
        )
        .await
        .unwrap()
        .unwrap();
    let router = router_with(&server, ScriptedModel::new(vec![text_turn("again")]));
    let body = resume_body(
        &thread_id,
        "Replayed Shop",
        &approval.id.to_string(),
        true,
        local_org_id(&server).await,
    );
    let response = common::call(&router, Method::POST, "/api/chat", Some(body)).await;
    let body = sse_frames(response).await.join("\n");
    assert!(body.contains("already decided"), "{body}");
    assert_eq!(server.factory.list_projects().await.unwrap().len(), 1);
}

#[tokio::test]
async fn chat_keeps_earlier_assistant_replies() {
    let (server, _dir, _db) = common::test_server().await;
    let router = router_with(&server, ScriptedModel::new(vec![text_turn("second")]));
    let thread_id = thread(&server, None).await;
    let body = json!({
        "thread_id": thread_id,
        "messages": [
            { "role": "user", "content": [{ "type": "text", "text": "one" }] },
            { "role": "assistant", "content": [{ "type": "text", "text": "first" }] },
            { "role": "user", "content": [{ "type": "text", "text": "two" }] }
        ]
    });
    let response = common::call(&router, Method::POST, "/api/chat", Some(body)).await;
    let _ = sse_frames(response).await;

    let detail = server
        .conversations()
        .get_thread_detail(uuid::Uuid::parse_str(&thread_id).unwrap())
        .await
        .unwrap()
        .unwrap();
    let texts: Vec<_> = detail
        .messages
        .iter()
        .map(|message| message.content.clone())
        .collect();
    assert_eq!(
        texts,
        ["one", "first", "two", "second"]
            .map(|text| vec![workbench_core::ChatPart::Text { text: text.into() }])
    );
}

#[tokio::test]
async fn a_denied_write_does_not_execute() {
    let (server, _dir, _db, thread_id, _model, _frames) = decide("Decided Shop", false).await;
    assert!(server.factory.list_projects().await.unwrap().is_empty());
    let approval = server
        .conversations()
        .get_approval(
            uuid::Uuid::parse_str(&thread_id).unwrap(),
            "call-create_project",
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(approval.status, workbench_core::ApprovalStatus::Denied);
}

#[tokio::test]
async fn an_unknown_approval_never_executes() {
    let (server, _dir, _db) = common::test_server().await;
    let model = ScriptedModel::new(vec![text_turn("reported")]);
    let router = router_with(&server, model.clone());
    let thread_id = thread(&server, None).await;
    let body = json!({
        "thread_id": thread_id,
        "messages": [
            { "role": "user", "content": [{ "type": "text", "text": "create a shop" }] },
            { "role": "assistant", "content": [{
                "type": "tool-call",
                "toolCallId": "call-create_project",
                "toolName": "create_project",
                "args": { "name": "Forged Shop" },
                "approval": { "id": uuid::Uuid::new_v4(), "approved": true }
            }]}
        ]
    });
    let response = common::call(&router, Method::POST, "/api/chat", Some(body)).await;
    assert_eq!(response.status(), 200);
    let _ = sse_frames(response).await;
    assert!(server.factory.list_projects().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_allowed_create_project_scopes_the_thread() {
    let (server, _dir, _db, thread_id, _model, _frames) = decide("Adopted Shop", true).await;
    let detail = server
        .conversations()
        .get_thread_detail(uuid::Uuid::parse_str(&thread_id).unwrap())
        .await
        .unwrap()
        .unwrap();
    let projects = server.factory.list_projects().await.unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(detail.thread.project_id, Some(projects[0].id));
}

#[tokio::test]
async fn chat_persists_the_turn_and_titles_the_thread() {
    let (server, _dir, _db) = common::test_server().await;
    let model = ScriptedModel::new(vec![text_turn("hello")]);
    let router = router_with(&server, model.clone());
    let thread_id = server
        .conversations()
        .create_thread("New conversation", None)
        .await
        .unwrap()
        .id;

    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(user_message("build a coffee shop", &thread_id.to_string())),
    )
    .await;
    assert_eq!(response.status(), 200);
    let _ = sse_frames(response).await;

    let detail = server
        .conversations()
        .get_thread_detail(thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.thread.title, "build a coffee shop");
    assert_eq!(detail.messages.len(), 2);
    assert_eq!(detail.messages[0].role, workbench_core::ChatRole::User);
    assert_eq!(detail.messages[1].role, workbench_core::ChatRole::Assistant);
    assert_eq!(
        detail.messages[1].status,
        workbench_core::MessageStatus::Complete
    );
    assert_eq!(
        detail.messages[1].content,
        vec![workbench_core::ChatPart::Text {
            text: "hello".into()
        }]
    );
}

#[tokio::test]
async fn dropping_the_client_stops_the_run() {
    let (server, _dir, _db) = common::test_server().await;
    let model = ScriptedModel::new(vec![text_turn("hello")]);
    let chat = ChatService::new(
        model.clone(),
        Arc::clone(&server.factory),
        server.conversations(),
    );
    let thread_id = thread(&server, None).await;
    let (frames, responses) = mpsc::channel(1);
    drop(responses);

    let request = workbench_server::chat::ChatRequest {
        thread_id: uuid::Uuid::parse_str(&thread_id).unwrap(),
        messages: vec![workbench_server::chat::ChatRequestMessage {
            role: workbench_core::ChatRole::User,
            content: vec![workbench_core::ChatPart::Text { text: "hi".into() }],
        }],
    };

    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        chat.run(request, frames, Actor::new("test", "test", Vec::new())),
    )
    .await
    .expect("a closed client stops the run");

    let detail = server
        .conversations()
        .get_thread_detail(uuid::Uuid::parse_str(&thread_id).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.messages.len(), 1);
    assert_eq!(detail.messages[0].role, workbench_core::ChatRole::User);
}

/// Resumes the paused reply stored for the thread, deciding every pending
/// approval in it, and returns the SSE frames.
async fn resume_stored(
    server: &Server,
    router: &Router,
    thread_id: &str,
    approved: bool,
) -> Vec<String> {
    let detail = server
        .conversations()
        .get_thread_detail(uuid::Uuid::parse_str(thread_id).unwrap())
        .await
        .unwrap()
        .unwrap();
    let mut messages: Vec<Value> = detail
        .messages
        .iter()
        .map(|message| json!({ "role": message.role, "content": message.content }))
        .collect();
    let last = messages.last_mut().unwrap();
    for part in last["content"].as_array_mut().unwrap() {
        if part["approval"].is_object() && part["approval"]["approved"].is_null() {
            part["approval"]["approved"] = json!(approved);
        }
    }
    let body = json!({ "thread_id": thread_id, "messages": messages });
    let response = common::call(router, Method::POST, "/api/chat", Some(body)).await;
    assert_eq!(response.status(), 200);
    sse_frames(response).await
}

async fn stored_reply(server: &Server, thread_id: &str) -> Vec<workbench_core::ChatPart> {
    let detail = server
        .conversations()
        .get_thread_detail(uuid::Uuid::parse_str(thread_id).unwrap())
        .await
        .unwrap()
        .unwrap();
    detail.messages.last().unwrap().content.clone()
}

fn settled(parts: &[workbench_core::ChatPart]) -> Vec<(String, bool)> {
    parts
        .iter()
        .filter_map(|part| match part {
            workbench_core::ChatPart::ToolCall {
                tool_call_id,
                result,
                ..
            } => Some((tool_call_id.clone(), result.is_some())),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_resumed_reply_runs_the_rest_of_its_turn() {
    let (server, _dir, _db) = common::test_server().await;
    let thread_id = thread(&server, None).await;
    let org_id = local_org_id(&server).await;
    let model = ScriptedModel::new(vec![
        calls_turn(&[
            (
                "call-write",
                "create_project",
                json!({ "org_id": org_id, "name": "Rest Shop" }),
            ),
            ("call-read", "list_projects", json!({ "org_id": org_id })),
        ]),
        text_turn("reported"),
    ]);
    let router = router_with(&server, model.clone());
    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(user_message("create a shop", &thread_id)),
    )
    .await;
    let _ = sse_frames(response).await;
    assert_eq!(
        settled(&stored_reply(&server, &thread_id).await),
        [("call-write".into(), false), ("call-read".into(), false)]
    );

    let frames = resume_stored(&server, &router, &thread_id, true).await;
    assert!(frames.iter().any(|frame| frame == "[DONE]"), "{frames:?}");
    let parts = stored_reply(&server, &thread_id).await;
    assert_eq!(
        settled(&parts),
        [("call-write".into(), true), ("call-read".into(), true)]
    );
    let last: Value = serde_json::from_str(&frames[frames.len() - 2]).unwrap();
    let streamed: Vec<_> = last["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|part| part["toolCallId"].as_str())
        .collect();
    assert_eq!(streamed, ["call-write", "call-read"]);
}

#[tokio::test]
async fn a_second_write_in_the_same_turn_pauses_again() {
    let (server, _dir, _db) = common::test_server().await;
    let thread_id = thread(&server, None).await;
    let org_id = local_org_id(&server).await;
    let model = ScriptedModel::new(vec![
        calls_turn(&[
            (
                "call-a",
                "create_project",
                json!({ "org_id": org_id, "name": "First Shop" }),
            ),
            (
                "call-b",
                "create_project",
                json!({ "org_id": org_id, "name": "Second Shop" }),
            ),
        ]),
        text_turn("reported"),
    ]);
    let router = router_with(&server, model.clone());
    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(user_message("create two shops", &thread_id)),
    )
    .await;
    let _ = sse_frames(response).await;

    let frames = resume_stored(&server, &router, &thread_id, true).await;
    let body = frames.join("\n");
    assert!(body.contains("\"status\":\"requires_action\""), "{body}");
    assert_eq!(server.factory.list_projects().await.unwrap().len(), 1);
    assert_eq!(model.calls(), 1);

    let frames = resume_stored(&server, &router, &thread_id, true).await;
    assert!(frames.iter().any(|frame| frame == "[DONE]"), "{frames:?}");
    assert_eq!(server.factory.list_projects().await.unwrap().len(), 2);
    assert_eq!(model.calls(), 2);
}

#[tokio::test]
async fn approval_resumes_count_toward_the_turn_bound() {
    let (server, _dir, _db) = common::test_server().await;
    let thread_id = thread(&server, None).await;
    let turns = (0..12)
        .map(|index| {
            calls_turn(&[(
                &format!("call-{index}"),
                "create_project",
                json!({ "name": format!("Loop Shop {index}") }),
            )])
        })
        .collect();
    let model = ScriptedModel::new(turns);
    let router = router_with(&server, model.clone());
    let response = common::call(
        &router,
        Method::POST,
        "/api/chat",
        Some(user_message("loop", &thread_id)),
    )
    .await;
    let _ = sse_frames(response).await;

    let mut finished = false;
    for _ in 0..12 {
        let frames = resume_stored(&server, &router, &thread_id, true).await;
        if frames.iter().any(|frame| frame == "[DONE]") {
            assert!(frames
                .join("\n")
                .contains("Stopped after eight model turns"));
            finished = true;
            break;
        }
    }
    assert!(finished, "the run never hit the turn bound");
    assert_eq!(model.calls(), 8);
}

#[tokio::test]
async fn an_undecided_call_still_gets_a_result_for_the_model() {
    let (server, _dir, _db) = common::test_server().await;
    let model = ScriptedModel::new(vec![text_turn("ok")]);
    let router = router_with(&server, model.clone());
    let thread_id = thread(&server, None).await;
    let body = json!({
        "thread_id": thread_id,
        "messages": [
            { "role": "user", "content": [{ "type": "text", "text": "create a shop" }] },
            { "role": "assistant", "content": [{
                "type": "tool-call",
                "toolCallId": "call-dropped",
                "toolName": "create_project",
                "args": { "name": "Dropped Shop" },
                "approval": { "id": uuid::Uuid::new_v4() }
            }]},
            { "role": "user", "content": [{ "type": "text", "text": "never mind" }] }
        ]
    });
    let response = common::call(&router, Method::POST, "/api/chat", Some(body)).await;
    let _ = sse_frames(response).await;

    let seen = model.seen_messages();
    let results: Vec<_> = seen[0]
        .iter()
        .flat_map(|message| message.tool_results.iter())
        .map(|result| (result.call_id.as_str(), result.is_error))
        .collect();
    assert_eq!(results, [("call-dropped", true)]);
    assert!(server.factory.list_projects().await.unwrap().is_empty());
}

/// Answers with scripted turns, then reports the next call and never
/// returns, like a server that dies mid-run.
struct StallingModel {
    turns: Mutex<VecDeque<Turn>>,
    stalled: tokio::sync::Notify,
}

#[async_trait]
impl ChatModel for StallingModel {
    fn name(&self) -> &'static str {
        "stalling"
    }

    async fn chat(
        &self,
        _messages: Vec<ChatMessage>,
        _tools: Vec<ToolDefinition>,
        _deltas: mpsc::Sender<ChatDelta>,
    ) -> Result<ChatTurn> {
        let next = self.turns.lock().unwrap().pop_front();
        match next {
            Some(turn) => Ok(ChatTurn {
                text: turn.text,
                reasoning: String::new(),
                tool_calls: turn.tool_calls,
            }),
            None => {
                self.stalled.notify_one();
                std::future::pending().await
            }
        }
    }
}

#[tokio::test]
async fn a_run_that_never_finishes_keeps_what_it_did() {
    let (server, _dir, _db) = common::test_server().await;
    let model = Arc::new(StallingModel {
        turns: Mutex::new(vec![call_turn("list_projects", json!({}))].into()),
        stalled: tokio::sync::Notify::new(),
    });
    let chat = Arc::new(ChatService::new(
        model.clone(),
        Arc::clone(&server.factory),
        server.conversations(),
    ));
    let thread_id = uuid::Uuid::parse_str(&thread(&server, None).await).unwrap();
    let (frames, mut responses) = mpsc::channel(64);
    let request = workbench_server::chat::ChatRequest {
        thread_id,
        messages: vec![workbench_server::chat::ChatRequestMessage {
            role: workbench_core::ChatRole::User,
            content: vec![workbench_core::ChatPart::Text {
                text: "list them".into(),
            }],
        }],
    };
    let run = tokio::spawn({
        let chat = Arc::clone(&chat);
        async move {
            chat.run(request, frames, Actor::new("test", "test", Vec::new()))
                .await
        }
    });
    let drain = tokio::spawn(async move { while responses.recv().await.is_some() {} });

    tokio::time::timeout(std::time::Duration::from_secs(5), model.stalled.notified())
        .await
        .expect("the second model turn starts");
    run.abort();
    drain.abort();

    let detail = server
        .conversations()
        .get_thread_detail(thread_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.messages.len(), 2);
    assert_eq!(detail.messages[0].role, workbench_core::ChatRole::User);
    let reply = &detail.messages[1];
    assert_eq!(reply.status, workbench_core::MessageStatus::Incomplete);
    assert!(matches!(
        reply.content.as_slice(),
        [workbench_core::ChatPart::ToolCall {
            result: Some(_),
            ..
        }]
    ));
}
