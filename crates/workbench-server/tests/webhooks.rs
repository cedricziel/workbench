mod common;

use axum::body::{to_bytes, Body};
use axum::http::{header, Method, Request, StatusCode};
use axum::response::Response;
use axum::Router;
use common::json;
use serde_json::{json, Value};
use tower::ServiceExt;
use workbench_core::test_support::TestDatabase;
use workbench_core::{hmac_sha256_hex, Config, ForgejoWebhookConfig, GithubConfig, WebhooksConfig};
use workbench_server::Server;

const FORGEJO_SECRET: &str = "forgejo-secret";
const GITHUB_SECRET: &str = "github-secret";

fn pull_request_payload(owner: &str) -> Value {
    json!({
        "action": "opened",
        "number": 7,
        "pull_request": {
            "number": 7,
            "title": "Add search",
            "body": "Adds a search box.",
            "html_url": format!("https://code.example.test/{owner}/widgets/pulls/7"),
            "head": { "sha": "abc123", "ref": "feature/search" },
            "base": { "ref": "main" }
        },
        "repository": {
            "name": "widgets",
            "full_name": format!("{owner}/widgets"),
            "html_url": format!("https://code.example.test/{owner}/widgets"),
            "owner": { "login": owner }
        },
        "sender": { "login": "alice" }
    })
}

async fn server_with_forgejo() -> (Server, tempfile::TempDir, TestDatabase) {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = TestDatabase::start().await;
    let webhooks = WebhooksConfig::new(
        Some(ForgejoWebhookConfig::new("acme", FORGEJO_SECRET)),
        None,
    );
    let server =
        Server::build_with_config(Config::local(dir.path(), db.url()).with_webhooks(webhooks))
            .await
            .expect("server builds");
    (server, dir, db)
}

async fn server_with_both() -> (Server, tempfile::TempDir, TestDatabase) {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = TestDatabase::start().await;
    let webhooks = WebhooksConfig::new(
        Some(ForgejoWebhookConfig::new("acme", FORGEJO_SECRET)),
        Some(GithubConfig::new(
            "acme",
            "gh-token",
            GITHUB_SECRET,
            "https://api.github.com",
            "https://github.com",
        )),
    );
    let server =
        Server::build_with_config(Config::local(dir.path(), db.url()).with_webhooks(webhooks))
            .await
            .expect("server builds");
    (server, dir, db)
}

async fn send(
    router: &Router,
    forge: &str,
    event: &str,
    delivery_id: &str,
    body: Body,
    secret: &str,
) -> Response {
    let bytes = to_bytes(body, usize::MAX).await.expect("body");
    let signature = hmac_sha256_hex(secret, &bytes);
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(format!("/webhooks/{forge}"))
        .header(header::CONTENT_TYPE, "application/json");
    if forge == "forgejo" {
        builder = builder
            .header("x-forgejo-event", event)
            .header("x-forgejo-delivery", delivery_id)
            .header("x-forgejo-signature", signature);
    } else {
        builder = builder
            .header("x-github-event", event)
            .header("x-github-delivery", delivery_id)
            .header("x-hub-signature-256", format!("sha256={signature}"));
    }
    router
        .clone()
        .oneshot(builder.body(Body::from(bytes)).expect("request"))
        .await
        .expect("router answers")
}

#[tokio::test]
async fn signed_delivery_is_stored_and_readable() {
    let (server, _dir, _db) = server_with_forgejo().await;
    let router = server.router();
    let payload = pull_request_payload("acme");

    let response = send(
        &router,
        "forgejo",
        "pull_request",
        "delivery-1",
        Body::from(payload.to_string()),
        FORGEJO_SECRET,
    )
    .await;
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let receipt = json(response).await;
    assert_eq!(receipt["status"], "ignored");
    assert_eq!(receipt["reason"], "no matching trigger");
    assert_eq!(receipt["delivery_id"], "delivery-1");
    let id = receipt["id"].as_str().expect("delivery uuid").to_string();

    let listed = json(common::call(&router, Method::GET, "/api/deliveries", None).await).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["id"], id);
    assert_eq!(listed[0]["provider"], "forgejo");
    assert_eq!(listed[0]["repository"], "acme/widgets");
    assert_eq!(listed[0]["number"], 7);

    let one =
        json(common::call(&router, Method::GET, &format!("/api/deliveries/{id}"), None).await)
            .await;
    assert_eq!(one["id"], id);
    assert_eq!(one["run_id"], Value::Null);
}

#[tokio::test]
async fn a_retried_delivery_is_idempotent() {
    let (server, _dir, _db) = server_with_forgejo().await;
    let router = server.router();
    let payload = pull_request_payload("acme");

    let first = send(
        &router,
        "forgejo",
        "pull_request",
        "delivery-1",
        Body::from(payload.to_string()),
        FORGEJO_SECRET,
    )
    .await;
    assert_eq!(first.status(), StatusCode::ACCEPTED);
    let first = json(first).await;

    let second = send(
        &router,
        "forgejo",
        "pull_request",
        "delivery-1",
        Body::from(payload.to_string()),
        FORGEJO_SECRET,
    )
    .await;
    assert_eq!(second.status(), StatusCode::OK);
    let second = json(second).await;
    assert_eq!(second["id"], first["id"]);

    let listed = json(common::call(&router, Method::GET, "/api/deliveries", None).await).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn tampered_signatures_are_rejected() {
    let (server, _dir, _db) = server_with_forgejo().await;
    let router = server.router();
    let payload = pull_request_payload("acme");
    let body = payload.to_string();
    let signature = hmac_sha256_hex(FORGEJO_SECRET, body.as_bytes());

    let request = Request::builder()
        .method(Method::POST)
        .uri("/webhooks/forgejo")
        .header("x-forgejo-event", "pull_request")
        .header("x-forgejo-delivery", "delivery-1")
        .header("x-forgejo-signature", signature)
        .header(header::AUTHORIZATION, "Bearer a-session-does-not-help")
        .body(Body::from(format!("{body} ")))
        .expect("request");
    let response = router.clone().oneshot(request).await.expect("response");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(json(response).await["error"], "invalid webhook signature");

    let listed = json(common::call(&router, Method::GET, "/api/deliveries", None).await).await;
    assert!(listed.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn duplicate_signature_headers_are_rejected() {
    let (server, _dir, _db) = server_with_forgejo().await;
    let router = server.router();
    let body = pull_request_payload("acme").to_string();
    let signature = hmac_sha256_hex(FORGEJO_SECRET, body.as_bytes());

    let request = Request::builder()
        .method(Method::POST)
        .uri("/webhooks/forgejo")
        .header("x-forgejo-event", "pull_request")
        .header("x-forgejo-signature", signature.clone())
        .header("x-gitea-signature", signature)
        .body(Body::from(body))
        .expect("request");
    let response = router.oneshot(request).await.expect("response");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn deliveries_outside_the_owner_scope_are_ignored() {
    let (server, _dir, _db) = server_with_forgejo().await;
    let router = server.router();
    let response = send(
        &router,
        "forgejo",
        "pull_request",
        "delivery-evil",
        Body::from(pull_request_payload("mallory").to_string()),
        FORGEJO_SECRET,
    )
    .await;
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let receipt = json(response).await;
    assert_eq!(receipt["status"], "ignored");
    assert_eq!(receipt["reason"], "repository outside configured owner");
}

#[tokio::test]
async fn unconfigured_providers_answer_not_found() {
    let (server, _dir, _db) = server_with_forgejo().await;
    let response = send(
        &server.router(),
        "github",
        "pull_request",
        "delivery-1",
        Body::from(pull_request_payload("acme").to_string()),
        GITHUB_SECRET,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn github_deliveries_use_the_prefixed_signature() {
    let (server, _dir, _db) = server_with_both().await;
    let response = send(
        &server.router(),
        "github",
        "pull_request",
        "delivery-gh",
        Body::from(pull_request_payload("acme").to_string()),
        GITHUB_SECRET,
    )
    .await;
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let receipt = json(response).await;
    assert_eq!(receipt["status"], "ignored");
}

#[tokio::test]
async fn signed_malformed_bodies_are_rejected() {
    let (server, _dir, _db) = server_with_forgejo().await;
    let response = send(
        &server.router(),
        "forgejo",
        "pull_request",
        "delivery-bad",
        Body::from("not json"),
        FORGEJO_SECRET,
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn oversized_bodies_are_rejected_before_verification() {
    let (server, _dir, _db) = server_with_forgejo().await;
    let huge = "x".repeat(1024 * 1024 + 1);
    let response = send(
        &server.router(),
        "forgejo",
        "pull_request",
        "delivery-huge",
        Body::from(huge),
        FORGEJO_SECRET,
    )
    .await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn unknown_deliveries_are_not_found() {
    let (server, _dir, _db) = server_with_forgejo().await;
    let response = common::call(
        &server.router(),
        Method::GET,
        "/api/deliveries/00000000-0000-0000-0000-000000000000",
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
