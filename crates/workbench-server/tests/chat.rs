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
    api, ChatDelta, ChatMessage, ChatModel, ChatToolCall, ChatTurn, Error, Result, ToolDefinition,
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

fn compact_id(name: &str) -> String {
    format!("call-{name}")
}

struct ScriptedModel {
    turns: Mutex<VecDeque<Turn>>,
    tools: Mutex<Vec<Vec<ToolDefinition>>>,
    calls: AtomicUsize,
}

impl ScriptedModel {
    fn new(turns: Vec<Turn>) -> Arc<Self> {
        Arc::new(Self {
            turns: Mutex::new(turns.into()),
            tools: Mutex::new(Vec::new()),
            calls: AtomicUsize::new(0),
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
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
        _messages: Vec<ChatMessage>,
        tools: Vec<ToolDefinition>,
        deltas: mpsc::Sender<ChatDelta>,
    ) -> Result<ChatTurn> {
        self.calls.fetch_add(1, Ordering::SeqCst);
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
    let project = common::create_project(&server.router(), Some("Coffee Shop")).await;
    let project_id = project["id"].as_str().unwrap().to_string();

    let model = ScriptedModel::new(vec![
        call_turn(
            "submit_attempt",
            json!({ "project_id": project_id, "prompt": "add opening hours" }),
        ),
        text_turn("The attempt is queued."),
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
    assert!(body.contains("\"toolName\":\"submit_attempt\""), "{body}");
    assert!(body.contains("\"toolCallId\":\"call-submit_attempt\""));
    assert!(body.contains("\"project_id\""));
    assert!(body.contains("The attempt is queued."), "{body}");
    assert_eq!(model.calls(), 2);

    let seen = model.seen_tools();
    assert_eq!(seen.len(), 2);
    let names: Vec<&str> = seen[0].iter().map(|tool| tool.name.as_str()).collect();
    assert!(names.contains(&"create_project"));
    assert!(names.contains(&"update_project"));
    assert!(names.contains(&"delete_project"));
    assert!(names.contains(&"wait_for_attempt"));
    assert!(names.contains(&"get_board"));
    assert_eq!(names.len(), api::OPERATIONS.len() + 1);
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
    assert_eq!(names.len(), api::OPERATIONS.len() + 1);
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
async fn creating_a_project_scopes_an_unscoped_thread() {
    let (server, _dir, _db) = common::test_server().await;
    let model = ScriptedModel::new(vec![
        call_turn("create_project", json!({ "name": "Adopted Shop" })),
        text_turn("created"),
    ]);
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
    let _ = sse_frames(response).await;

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

    tokio::time::timeout(std::time::Duration::from_secs(2), chat.run(request, frames))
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
