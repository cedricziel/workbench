mod common;

use axum::http::{Method, StatusCode};
use common::{call, create_project, json, test_server};
use serde_json::json;
use uuid::Uuid;
use workbench_core::{
    ChatPart, ChatRole, ConversationStore, MessageStatus, NewThreadMessage, PostgresStore,
};

async fn create_thread(router: &axum::Router, body: serde_json::Value) -> serde_json::Value {
    let response = call(router, Method::POST, "/api/threads", Some(body)).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    json(response).await
}

#[tokio::test]
async fn create_list_and_read_a_thread() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();

    let thread = create_thread(&router, json!({"title": "Coffee shop"})).await;
    let id = thread["id"].as_str().unwrap();
    assert_eq!(thread["title"], "Coffee shop");
    assert!(thread["project_id"].is_null());

    let list = call(&router, Method::GET, "/api/threads", None).await;
    assert_eq!(list.status(), StatusCode::OK);
    let list = json(list).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], id);

    let detail = call(&router, Method::GET, &format!("/api/threads/{id}"), None).await;
    assert_eq!(detail.status(), StatusCode::OK);
    let detail = json(detail).await;
    assert_eq!(detail["id"], id);
    assert_eq!(detail["messages"], json!([]));
}

#[tokio::test]
async fn an_empty_title_becomes_the_default_and_long_titles_are_rejected() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();

    let thread = create_thread(&router, json!({"title": "   "})).await;
    assert_eq!(thread["title"], "New conversation");

    let long = "x".repeat(61);
    let response = call(
        &router,
        Method::POST,
        "/api/threads",
        Some(json!({"title": long})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn list_filters_by_project() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    let first = create_project(&router, Some("Coffee Shop")).await;
    let second = create_project(&router, Some("Bakery")).await;

    create_thread(
        &router,
        json!({"project_id": first["id"], "title": "first"}),
    )
    .await;
    create_thread(
        &router,
        json!({"project_id": second["id"], "title": "second"}),
    )
    .await;
    create_thread(&router, json!({"title": "unscoped"})).await;

    let response = call(
        &router,
        Method::GET,
        &format!("/api/threads?project_id={}", first["id"].as_str().unwrap()),
        None,
    )
    .await;
    let list = json(response).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["title"], "first");

    let all = call(&router, Method::GET, "/api/threads", None).await;
    assert_eq!(json(all).await.as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn rename_a_thread() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    let thread = create_thread(&router, json!({"title": "Launch"})).await;
    let id = thread["id"].as_str().unwrap();

    let response = call(
        &router,
        Method::PATCH,
        &format!("/api/threads/{id}"),
        Some(json!({"title": "Launch plan"})),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["title"], "Launch plan");
}

#[tokio::test]
async fn an_unscoped_thread_adopts_a_project_once() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    let first = create_project(&router, Some("Coffee Shop")).await;
    let second = create_project(&router, Some("Bakery")).await;
    let thread = create_thread(&router, json!({"title": "Launch"})).await;
    let id = thread["id"].as_str().unwrap();

    let adopted = call(
        &router,
        Method::PATCH,
        &format!("/api/threads/{id}"),
        Some(json!({"project_id": first["id"]})),
    )
    .await;
    assert_eq!(adopted.status(), StatusCode::OK);
    assert_eq!(json(adopted).await["project_id"], first["id"]);

    let conflict = call(
        &router,
        Method::PATCH,
        &format!("/api/threads/{id}"),
        Some(json!({"project_id": second["id"]})),
    )
    .await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);

    let unchanged = call(&router, Method::GET, &format!("/api/threads/{id}"), None).await;
    assert_eq!(json(unchanged).await["project_id"], first["id"]);
}

#[tokio::test]
async fn delete_a_thread_keeps_its_project() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    let project = create_project(&router, Some("Coffee Shop")).await;
    let thread = create_thread(&router, json!({"project_id": project["id"]})).await;
    let id = thread["id"].as_str().unwrap();

    let response = call(&router, Method::DELETE, &format!("/api/threads/{id}"), None).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let gone = call(&router, Method::GET, &format!("/api/threads/{id}"), None).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);

    let project_read = call(
        &router,
        Method::GET,
        &format!("/api/projects/{}", project["id"].as_str().unwrap()),
        None,
    )
    .await;
    assert_eq!(project_read.status(), StatusCode::OK);
}

#[tokio::test]
async fn malformed_and_unknown_inputs_are_rejected() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();

    let malformed = call(
        &router,
        Method::POST,
        "/api/threads",
        Some(json!({"title": 42})),
    )
    .await;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);

    let missing = call(
        &router,
        Method::GET,
        &format!("/api/threads/{}", Uuid::new_v4()),
        None,
    )
    .await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    let unknown_project = call(
        &router,
        Method::POST,
        "/api/threads",
        Some(json!({"project_id": Uuid::new_v4()})),
    )
    .await;
    assert_eq!(unknown_project.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn recently_updated_threads_come_first() {
    let (server, _dir, db) = test_server().await;
    let router = server.router();
    let store = PostgresStore::connect(db.url()).await.unwrap();

    let first = store.create_thread("First", None).await.unwrap();
    let second = store.create_thread("Second", None).await.unwrap();
    store
        .replace_messages(
            first.id,
            vec![NewThreadMessage {
                role: ChatRole::User,
                content: vec![ChatPart::Text { text: "hi".into() }],
                status: MessageStatus::Complete,
            }],
        )
        .await
        .unwrap();

    let list = call(&router, Method::GET, "/api/threads", None).await;
    let list = json(list).await;
    assert_eq!(list[0]["id"], first.id.to_string());
    assert_eq!(list[1]["id"], second.id.to_string());
}

#[tokio::test]
async fn deleting_a_project_clears_the_thread_scope() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();
    let project = create_project(&router, Some("Coffee Shop")).await;
    let thread = create_thread(&router, json!({"project_id": project["id"]})).await;
    let id = thread["id"].as_str().unwrap();
    let project_id = project["id"].as_str().unwrap();

    let response = call(
        &router,
        Method::DELETE,
        &format!("/api/projects/{project_id}"),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);

    let detail = call(&router, Method::GET, &format!("/api/threads/{id}"), None).await;
    assert_eq!(detail.status(), StatusCode::OK);
    assert!(json(detail).await["project_id"].is_null());
}

#[tokio::test]
async fn messages_survive_a_reload_and_stay_in_their_thread() {
    let (server, _dir, db) = test_server().await;
    let router = server.router();
    let store = PostgresStore::connect(db.url()).await.unwrap();

    let first = store.create_thread("First", None).await.unwrap();
    let second = store.create_thread("Second", None).await.unwrap();
    let user = NewThreadMessage {
        role: ChatRole::User,
        content: vec![ChatPart::Text {
            text: "build a coffee shop".into(),
        }],
        status: MessageStatus::Complete,
    };
    let assistant = NewThreadMessage {
        role: ChatRole::Assistant,
        content: vec![ChatPart::Text {
            text: "created".into(),
        }],
        status: MessageStatus::Complete,
    };
    store
        .replace_messages(first.id, vec![user.clone(), assistant.clone()])
        .await
        .unwrap();

    let detail = call(
        &router,
        Method::GET,
        &format!("/api/threads/{}", first.id),
        None,
    )
    .await;
    let detail = json(detail).await;
    let messages = detail["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[1]["content"][0]["text"], "created");

    let other = call(
        &router,
        Method::GET,
        &format!("/api/threads/{}", second.id),
        None,
    )
    .await;
    assert_eq!(json(other).await["messages"], json!([]));
}
