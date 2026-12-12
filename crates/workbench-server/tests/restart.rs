mod common;

use axum::http::Method;
use common::*;
use workbench_core::test_support::TestDatabase;
use workbench_core::{Attempt, Config, Counts, Project, Stage};
use workbench_server::build_info::BuildInfo;
use workbench_server::Server;

#[tokio::test]
async fn restart_preserves_projects_attempts_and_the_served_page() {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = TestDatabase::start().await;
    let server = Server::build_with_config(Config::local(dir.path(), db.url()))
        .await
        .expect("initial build");
    let router = server.router();

    let project = create_project(&router, "coffee-shop").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let attempt = submit_attempt(&router, &project_id, "first prompt survives restart").await;
    let attempt_id = uuid(&attempt["id"]);
    wait_for_deployed_and_live(&server, attempt_id).await;

    let page_before =
        text(call(&router, Method::GET, "/apps/test-org/coffee-shop/", None).await).await;
    assert!(page_before.contains("first prompt survives restart"));

    // Simulate a process that died mid-attempt.
    let project_model: Project = serde_json::from_value(project.clone()).expect("project json");
    let mut interrupted = Attempt::new(&project_model, "interrupted attempt");
    interrupted.stage = Stage::Generating;
    server
        .factory
        .store()
        .insert_attempt(interrupted.clone())
        .await
        .expect("seed interrupted attempt");

    drop(router);
    drop(server);

    let server = Server::build_with_config(Config::local(dir.path(), db.url()))
        .await
        .expect("rebuild on the same data dir");
    server
        .factory
        .recover()
        .await
        .expect("recover on serve startup");
    server.factory.start_dispatch();
    let router = server.router();

    let projects = json(call(&router, Method::GET, "/api/projects", None).await).await;
    let projects = projects.as_array().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0]["id"], project_id.as_str());
    assert_eq!(projects[0]["slug"], "coffee-shop");

    let restored = json(
        call(
            &router,
            Method::GET,
            &format!("/api/attempts/{attempt_id}"),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(restored["stage"], "deployed");
    assert_eq!(restored["deployment"]["url"], "/apps/test-org/coffee-shop/");
    assert!(!restored["logs"].as_array().unwrap().is_empty());

    let failed = json(
        call(
            &router,
            Method::GET,
            &format!("/api/attempts/{}", interrupted.id),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(failed["stage"], "failed");
    assert!(failed["error"]
        .as_str()
        .unwrap()
        .contains("interrupted by restart"));
    assert!(failed["deployment"].is_null());
    assert!(failed["logs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|line| line["message"].as_str().unwrap().contains("restart")));

    let page_after =
        text(call(&router, Method::GET, "/apps/test-org/coffee-shop/", None).await).await;
    assert_eq!(page_after, page_before);

    let health = json(call(&router, Method::GET, "/api/health", None).await).await;
    assert_eq!(
        health,
        BuildInfo::CURRENT.health(Counts {
            projects: 1,
            attempts: 2
        })
    );

    let next = submit_attempt(&router, &project_id, "an attempt after the restart").await;
    assert_eq!(next["stage"], "queued");
    wait_for_deployed(server.factory.as_ref(), uuid(&next["id"])).await;
}
