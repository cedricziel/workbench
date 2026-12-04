mod common;

use axum::http::{Method, StatusCode};
use common::*;

/// Offline end-to-end: two attempts on one project produce two commits on two
/// `attempt/<id>` branches in the local bare repository, and the stable URL serves the newer prompt.
#[tokio::test]
async fn two_attempts_commit_twice_and_serve_the_latest_prompt() {
    let (server, dir, _db) = test_server().await;
    let router = server.router();

    let project = create_project(&router, "Coffee Shop").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let slug = project["slug"].as_str().unwrap().to_string();
    let project_url = project["url"].as_str().unwrap().to_string();
    let repository_url = project["repository_url"].as_str().unwrap().to_string();
    assert!(repository_url.starts_with("file://"), "{repository_url}");

    let first = submit_attempt(&router, &project_id, "first prompt builds the shop").await;
    wait_for_deployed_and_live(&server, uuid(&first["id"])).await;

    let second = submit_attempt(&router, &project_id, "second prompt adds opening hours").await;
    let second = wait_for_deployed_and_live(&server, uuid(&second["id"])).await;
    assert_eq!(second.deployment.as_ref().unwrap().url, project_url);

    let bare = repo_path(dir.path(), &slug);
    assert_eq!(git_rev_list_count(&bare).await, 2);
    let subjects = git_log_subjects(&bare).await;
    let first_id = first["id"].as_str().unwrap();
    let second_id = second.id.to_string();
    let mut branches = git_branches(&bare).await;
    branches.sort();
    let mut expected = vec![
        format!("refs/heads/attempt/{first_id}"),
        format!("refs/heads/attempt/{second_id}"),
    ];
    expected.sort();
    assert_eq!(
        branches, expected,
        "attempts push only attempt/<id> branches"
    );
    assert!(
        subjects.iter().any(|subject| subject.contains(first_id)),
        "commit messages should name the first attempt: {subjects:?}"
    );
    assert!(
        subjects.iter().any(|subject| subject.contains(&second_id)),
        "commit messages should name the second attempt: {subjects:?}"
    );

    let page = text(call(&router, Method::GET, "/apps/projects/coffee-shop/", None).await).await;
    assert!(page.contains("second prompt adds opening hours"));
    assert!(!page.contains("first prompt builds the shop"));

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
    assert_eq!(attempts[0]["id"], second_id);
    assert_eq!(attempts[1]["id"], first_id);
    assert_eq!(attempts[0]["deployment"]["url"], project_url);
    assert_eq!(attempts[1]["deployment"]["url"], project_url);

    let health = json(call(&router, Method::GET, "/api/health", None).await).await;
    assert_eq!(health["projects"], 1);
    assert_eq!(health["attempts"], 2);

    assert_eq!(
        call(&router, Method::GET, "/apps/projects/coffee-shop", None)
            .await
            .status(),
        StatusCode::PERMANENT_REDIRECT
    );
}
