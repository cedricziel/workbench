mod common;

use axum::http::{Method, StatusCode};
use common::*;

/// Task 12.3: a repository failure fails only the attempt; the project, its
/// history, the published app, and future submissions all survive.
#[tokio::test]
async fn a_repository_failure_does_not_disturb_the_published_app() {
    let (server, dir, _db) = test_server().await;
    let router = server.router();

    let project = create_project(&router, "coffee-shop").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let slug = project["slug"].as_str().unwrap().to_string();
    let repository_name = project["repository_url"]
        .as_str()
        .unwrap()
        .strip_prefix("file://")
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .trim_end_matches(".git");

    let first = submit_attempt(&router, &project_id, "content A is published").await;
    wait_for_deployed_and_live(&server, uuid(&first["id"])).await;
    let page = text(call(&router, Method::GET, "/apps/test-org/coffee-shop/", None).await).await;
    assert!(page.contains("content A is published"));

    // Break the repository: the next clone and/or push cannot succeed.
    tokio::fs::remove_dir_all(repo_path(dir.path(), repository_name))
        .await
        .expect("remove the bare repository");

    let second = submit_attempt(&router, &project_id, "content B must fail").await;
    let second = wait_for_failed(server.factory.as_ref(), uuid(&second["id"])).await;
    let error = second
        .error
        .clone()
        .expect("failed attempt records an error");
    assert!(
        error.contains("repository"),
        "error should name the repository failure: {error}"
    );
    assert!(second.deployment.is_none());

    // The project is still readable and the previously deployed app still serves.
    let read = call(
        &router,
        Method::GET,
        &format!("/api/projects/{project_id}"),
        None,
    )
    .await;
    assert_eq!(read.status(), StatusCode::OK);
    assert_eq!(json(read).await["slug"], slug);

    let intact = text(call(&router, Method::GET, "/apps/test-org/coffee-shop/", None).await).await;
    assert!(intact.contains("content A is published"));
    assert!(!intact.contains("content B must fail"));

    let attempts = json(
        call(
            &router,
            Method::GET,
            &format!("/api/projects/{project_id}/attempts"),
            None,
        )
        .await,
    )
    .await;
    let attempts = attempts.as_array().unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0]["stage"], "failed");
    assert_eq!(attempts[1]["stage"], "deployed");

    // A later submission is still accepted, even though it will also fail.
    let third = submit_attempt(&router, &project_id, "content C is accepted").await;
    assert_eq!(third["stage"], "queued");
    let third = wait_for_failed(server.factory.as_ref(), uuid(&third["id"])).await;
    assert_eq!(third.stage.as_str(), "failed");

    let health = json(call(&router, Method::GET, "/api/health", None).await).await;
    assert_eq!(health["projects"], 1);
    assert_eq!(health["attempts"], 3);
}
