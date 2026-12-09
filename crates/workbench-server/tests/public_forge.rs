//! The internal forge address never reaches a client.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::json;
use workbench_server::mcp::Toolset;

const PUBLIC_CLONE_URL: &str = "https://code.example.test/workbench/workbench-demo.git";

async fn get_text(router: &axum::Router, uri: &str) -> String {
    let response = call(router, Method::GET, uri, None).await;
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
    text(response).await
}

#[tokio::test]
async fn http_responses_show_the_public_repository_url() {
    let (server, project, attempt, _dir, _db) = forge_server(Some(PUBLIC_FORGE)).await;
    let router = server.router();
    let id = project.id;

    let listed = json(call(&router, Method::GET, "/api/projects", None).await).await;
    assert_eq!(listed[0]["repository_url"], PUBLIC_CLONE_URL);
    assert_eq!(listed[0]["repository_origin"], "managed");

    let fetched =
        json(call(&router, Method::GET, &format!("/api/projects/{id}"), None).await).await;
    assert_eq!(fetched["repository_url"], PUBLIC_CLONE_URL);

    let renamed = json(
        call(
            &router,
            Method::PATCH,
            &format!("/api/projects/{id}"),
            Some(json!({ "name": "Renamed" })),
        )
        .await,
    )
    .await;
    assert_eq!(renamed["repository_url"], PUBLIC_CLONE_URL);

    for uri in [
        "/api/projects".to_string(),
        format!("/api/projects/{id}"),
        format!("/api/projects/{id}/attempts"),
        format!("/api/attempts/{}", attempt.id),
        format!("/api/projects/{id}/board"),
        "/api/overview".to_string(),
    ] {
        assert_no_internal_forge(&uri, &get_text(&router, &uri).await);
    }
}

#[tokio::test]
async fn http_responses_without_a_public_host_are_host_free() {
    let (server, project, attempt, _dir, _db) = forge_server(None).await;
    let router = server.router();

    let fetched = json(
        call(
            &router,
            Method::GET,
            &format!("/api/projects/{}", project.id),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(fetched["repository_url"], "workbench/workbench-demo");

    let stored = json(
        call(
            &router,
            Method::GET,
            &format!("/api/attempts/{}", attempt.id),
            None,
        )
        .await,
    )
    .await;
    let log = stored["logs"][1]["message"].as_str().unwrap();
    assert_eq!(log, "committed and pushed to workbench/workbench-demo.git");
    assert_no_internal_forge("attempt", &stored.to_string());
}

#[tokio::test]
async fn attaching_a_repository_that_is_already_attached_does_not_leak_the_host() {
    let (server, _project, _attempt, _dir, _db) = forge_server(Some(PUBLIC_FORGE)).await;
    let router = server.router();

    let response = call(
        &router,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Attached", "repository_url": PUBLIC_CLONE_URL })),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_no_internal_forge("conflict", &text(response).await);
}

/// Frames read after the rename before giving up on `project.updated`.
const MAX_FRAMES_BEFORE_PROJECT_UPDATED: usize = 32;

#[tokio::test]
async fn event_stream_frames_never_carry_the_internal_host() {
    let (server, project, _attempt, _dir, _db) = forge_server(Some(PUBLIC_FORGE)).await;
    let router = server.router();

    let response = call(&router, Method::GET, "/api/events", None).await;
    let mut frames = Frames::new(response.into_body());
    // The resync frame is sent on connect, so the subscription exists now.
    let resync = frames.next_block().await;
    assert!(resync.starts_with("event: resync\n"), "{resync}");
    assert_no_internal_forge("resync frame", &resync);

    let renamed = call(
        &router,
        Method::PATCH,
        &format!("/api/projects/{}", project.id),
        Some(json!({ "name": "Renamed" })),
    )
    .await;
    assert_eq!(renamed.status(), StatusCode::OK);

    // The seeded attempt is dispatched against the internal host and publishes
    // its own events, so frames other than project.updated may come first.
    // Every frame is a leak surface; check each until project.updated arrives.
    for _ in 0..MAX_FRAMES_BEFORE_PROJECT_UPDATED {
        let frame = frames.next_block().await;
        assert_no_internal_forge("event frame", &frame);
        if frame.starts_with("event: project.updated\n") {
            assert!(frame.contains(PUBLIC_CLONE_URL), "{frame}");
            return;
        }
    }
    panic!("no project.updated frame within {MAX_FRAMES_BEFORE_PROJECT_UPDATED} frames");
}

#[tokio::test]
async fn mcp_results_never_carry_the_internal_host() {
    let (server, project, attempt, _dir, _db) = forge_server(Some(PUBLIC_FORGE)).await;
    let toolset = Toolset::new(server.factory.clone());

    let fetched = toolset
        .call("get_project", json!({ "id": project.id }))
        .await
        .unwrap();
    assert_eq!(
        fetched["structuredContent"]["repository_url"],
        PUBLIC_CLONE_URL
    );

    for (tool, arguments) in [
        ("list_projects", json!({ "org_id": project.org_id })),
        (
            "get_project",
            json!({ "org_id": project.org_id, "slug": "demo" }),
        ),
        ("list_attempts", json!({ "project_id": project.id })),
        ("get_attempt", json!({ "id": attempt.id })),
        ("get_board", json!({ "project_id": project.id })),
        (
            "create_project",
            json!({ "org_id": project.org_id, "repository_url": PUBLIC_CLONE_URL }),
        ),
    ] {
        let result = toolset.call(tool, arguments).await.unwrap();
        assert_no_internal_forge(tool, &result.to_string());
    }
}

/// Text a failed clone leaves behind: the address starts a line, so in the
/// serialized JSON body it is preceded by the escape `\n`, not by a newline.
fn multiline_forge_text() -> String {
    format!(
        "cloning failed\n192.168.178.6:30142 unreachable\n192.168.178.6 refused\n\
         tab\t192.168.178.6:30142/x\ncloning failed\n{INTERNAL_CLONE_URL}\n{INTERNAL_FORGE}/api/v1/repos"
    )
}

async fn seed_multiline_attempt(
    server: &workbench_server::Server,
    project: &workbench_core::Project,
) -> uuid::Uuid {
    let mut attempt = workbench_core::Attempt::new(project, "multiline");
    attempt.log(multiline_forge_text());
    attempt.error = Some(multiline_forge_text());
    let id = attempt.id;
    server
        .factory
        .store()
        .insert_attempt(attempt)
        .await
        .expect("seed attempt");
    id
}

#[tokio::test]
async fn an_address_that_starts_a_line_is_redacted_in_the_serialized_body() {
    let (server, project, _attempt, _dir, _db) = forge_server(Some(PUBLIC_FORGE)).await;
    let id = seed_multiline_attempt(&server, &project).await;

    let body = get_text(&server.router(), &format!("/api/attempts/{id}")).await;
    assert!(body.contains(r"\n"), "fixture lost its escapes: {body}");
    assert_no_internal_forge("GET /api/attempts/{id}", &body);

    let toolset = Toolset::new(server.factory.clone());
    let result = toolset
        .call("get_attempt", json!({ "id": id }))
        .await
        .unwrap();
    assert_no_internal_forge("get_attempt", &result.to_string());
    assert_no_internal_forge(
        "get_attempt content text",
        result["content"][0]["text"].as_str().unwrap(),
    );
}

#[tokio::test]
async fn attaching_the_factory_repository_is_refused_through_the_api() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = workbench_core::test_support::TestDatabase::start().await;
    let values = std::collections::HashMap::from([
        ("WORKBENCH_DATA_DIR", dir.path().to_str().unwrap()),
        ("WORKBENCH_DATABASE_URL", db.url()),
        ("WORKBENCH_FORGEJO_HOST", INTERNAL_FORGE),
        ("WORKBENCH_FORGEJO_OWNER", "workbench"),
        ("WORKBENCH_FORGEJO_TOKEN", "test-token"),
        ("WORKBENCH_FACTORY_REPOSITORY", "acme/workbench"),
    ]);
    let config = workbench_core::Config::from_lookup(|key| values.get(key).map(|v| v.to_string()))
        .expect("forge config");
    let server = workbench_server::Server::build_with_config(config)
        .await
        .expect("server");
    let router = server.router();

    let response = call(
        &router,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Factory",
            "repository_url": format!("{INTERNAL_FORGE}/acme/workbench.git"),
        })),
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = text(response).await;
    assert!(
        body.contains("that is the repository workbench is built from"),
        "{body}"
    );
}
