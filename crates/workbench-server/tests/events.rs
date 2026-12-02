mod common;

use axum::body::{Body, BodyDataStream};
use axum::http::{header, Method, Request, StatusCode};
use common::*;
use serde_json::Value;
use std::time::Duration;
use tokio_stream::StreamExt;
use tower::ServiceExt;

struct Frames {
    stream: BodyDataStream,
    buffer: String,
}

impl Frames {
    fn new(body: Body) -> Self {
        Self {
            stream: body.into_data_stream(),
            buffer: String::new(),
        }
    }

    async fn next_block(&mut self) -> String {
        loop {
            if let Some(index) = self.buffer.find("\n\n") {
                let block = self.buffer[..index].to_string();
                self.buffer.drain(..index + 2);
                return block;
            }
            let chunk = tokio::time::timeout(Duration::from_secs(5), self.stream.next())
                .await
                .expect("event frame timed out")
                .expect("event stream ended")
                .expect("event body chunk");
            self.buffer.push_str(&String::from_utf8_lossy(&chunk));
        }
    }

    async fn next_event(&mut self, name: &str) -> String {
        loop {
            let block = self.next_block().await;
            if block.starts_with(&format!("event: {name}\n")) {
                return block;
            }
        }
    }
}

fn data(block: &str) -> Value {
    let data = block
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .expect("data line");
    serde_json::from_str(data).expect("JSON data payload")
}

#[tokio::test]
async fn event_stream_starts_with_resync_and_forwards_project_events() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();

    let response = call(&router, Method::GET, "/api/events", None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .unwrap()
            .to_str()
            .unwrap(),
        "text/event-stream"
    );

    let mut frames = Frames::new(response.into_body());
    let resync = frames.next_block().await;
    assert!(resync.starts_with("event: resync\n"), "{resync}");
    assert!(resync.contains("id: 0\n"), "{resync}");
    assert_eq!(data(&resync)["seq"], 0);

    let project = create_project(&router, Some("Live Shop")).await;
    let created = frames.next_event("project.created").await;
    assert!(created.contains("id: 1\n"), "{created}");
    let payload = data(&created);
    assert_eq!(payload["id"], project["id"]);
    assert_eq!(payload["slug"], "live-shop");
    assert_eq!(payload["name"], "Live Shop");

    let renamed = call(
        &router,
        Method::PATCH,
        &format!("/api/projects/{}", project["id"].as_str().unwrap()),
        Some(serde_json::json!({ "name": "Roastery" })),
    )
    .await;
    assert_eq!(renamed.status(), StatusCode::OK);

    let updated = frames.next_event("project.updated").await;
    assert!(updated.contains("id: 2\n"), "{updated}");
    assert_eq!(data(&updated)["name"], "Roastery");
}

#[tokio::test]
async fn dropping_a_subscriber_leaves_the_factory_and_other_subscribers_running() {
    let (server, _dir, _db) = test_server().await;
    let router = server.router();

    let dropped = call(&router, Method::GET, "/api/events", None).await;
    drop(dropped);

    let response = call(&router, Method::GET, "/api/events", None).await;
    let mut frames = Frames::new(response.into_body());
    let _ = frames.next_block().await;

    let project = create_project(&router, Some("Survivor")).await;
    frames.next_event("project.created").await;

    let attempt = submit_attempt(&router, project["id"].as_str().unwrap(), "make a page").await;
    frames.next_event("attempt.queued").await;

    let attempt = wait_for_deployed(&server.factory, uuid(&attempt["id"])).await;
    assert_eq!(attempt.stage, workbench_core::Stage::Deployed);

    let deployed = frames.next_event("deployment.activated").await;
    assert_eq!(data(&deployed)["attempt_id"], attempt.id.to_string());
}

#[tokio::test]
async fn event_stream_rejects_a_cross_origin_browser_request() {
    let (server, _dir, _db) = test_server().await;
    let request = Request::builder()
        .method(Method::GET)
        .uri("/api/events")
        .header(header::HOST, "workbench.test")
        .header(header::ORIGIN, "https://evil.example")
        .body(Body::empty())
        .unwrap();

    let response = server
        .router()
        .oneshot(request)
        .await
        .expect("router should answer");
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}
