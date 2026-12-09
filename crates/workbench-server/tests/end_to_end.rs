mod common;

use axum::http::{Method, StatusCode};
use common::*;

/// Offline end-to-end: each attempt commits its spec before generated files,
/// and the stable URL serves the newer prompt.
#[tokio::test]
async fn two_attempts_commit_twice_and_serve_the_latest_prompt() {
    let (server, dir, _db) = test_server().await;
    let router = server.router();

    let project = create_project(&router, "Coffee Shop").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let project_url = project["url"].as_str().unwrap().to_string();
    let repository_url = project["repository_url"].as_str().unwrap().to_string();
    assert!(repository_url.starts_with("file://"), "{repository_url}");
    let repository_name = repository_url
        .strip_prefix("file://")
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .trim_end_matches(".git");
    let bare = repo_path(dir.path(), repository_name);
    let main_head = git_rev_parse(&bare, "refs/heads/main").await;

    let first = submit_attempt(&router, &project_id, "first prompt builds the shop").await;
    wait_for_deployed_and_live(&server, uuid(&first["id"])).await;

    let second = submit_attempt(&router, &project_id, "second prompt adds opening hours").await;
    let second = wait_for_deployed_and_live(&server, uuid(&second["id"])).await;
    assert_eq!(second.deployment.as_ref().unwrap().url, project_url);

    assert_eq!(git_rev_list_count(&bare).await, 5);
    let subjects = git_log_subjects(&bare).await;
    let first_id = first["id"].as_str().unwrap();
    let second_id = second.id.to_string();
    let mut branches = git_branches(&bare).await;
    branches.sort();
    let mut expected = vec![
        "refs/heads/main".to_string(),
        format!("refs/heads/attempt/{first_id}"),
        format!("refs/heads/attempt/{second_id}"),
    ];
    expected.sort();
    assert_eq!(
        branches, expected,
        "the repository holds main plus one attempt/<id> branch per attempt"
    );
    assert_eq!(
        git_rev_parse(&bare, "refs/heads/main").await,
        main_head,
        "attempts never move the provisioned default branch"
    );
    for id in [first_id, second_id.as_str()] {
        assert_eq!(
            git_rev_parse(&bare, &format!("refs/heads/attempt/{id}^^")).await,
            main_head
        );
        let spec = git_show(&bare, &format!("refs/heads/attempt/{id}:SPEC.md")).await;
        assert!(spec.starts_with("## Product intent\n"), "{spec}");
        assert!(spec.contains("## Requirements\n"), "{spec}");
    }
    assert!(
        subjects.iter().any(|subject| subject == "initial commit"),
        "the provisioning commit is on main: {subjects:?}"
    );
    assert!(
        subjects.iter().any(|subject| subject.contains(first_id)),
        "commit messages should name the first attempt: {subjects:?}"
    );
    assert!(
        subjects.iter().any(|subject| subject.contains(&second_id)),
        "commit messages should name the second attempt: {subjects:?}"
    );

    let page = text(call(&router, Method::GET, "/apps/test-org/coffee-shop/", None).await).await;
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
        call(&router, Method::GET, "/apps/test-org/coffee-shop", None)
            .await
            .status(),
        StatusCode::PERMANENT_REDIRECT
    );
}

async fn git_show(repo: &std::path::Path, revision: &str) -> String {
    let output = tokio::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["show", revision])
        .output()
        .await
        .expect("git should run");
    assert!(
        output.status.success(),
        "git show {revision} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf-8")
}

/// A managed project that has only ever run attempts still has its default
/// branch, so a workspace checkout and a pull request against `main` both work.
#[tokio::test]
async fn managed_project_with_only_attempts_has_a_main_for_workspaces_and_pull_requests() {
    let pull_requests = std::sync::Arc::new(BranchCheckingPullRequests::default());
    let (server, dir, _db) = test_server_with(pull_requests.clone()).await;
    let router = server.router();

    let project = create_project(&router, "Notes").await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let repository_name = project["repository_url"]
        .as_str()
        .unwrap()
        .strip_prefix("file://")
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .trim_end_matches(".git");
    let bare = repo_path(dir.path(), repository_name);
    let main_head = git_rev_parse(&bare, "refs/heads/main").await;

    let attempt = submit_attempt(&router, &project_id, "a notes page").await;
    wait_for_deployed_and_live(&server, uuid(&attempt["id"])).await;
    assert_eq!(git_rev_parse(&bare, "refs/heads/main").await, main_head);

    let thread = json(
        call(
            &router,
            Method::POST,
            "/api/threads",
            Some(serde_json::json!({ "title": "Work", "project_id": project_id })),
        )
        .await,
    )
    .await;
    let opened = call(
        &router,
        Method::POST,
        "/api/workspaces",
        Some(serde_json::json!({ "thread_id": thread["id"] })),
    )
    .await;
    assert_eq!(opened.status(), StatusCode::CREATED);
    let workspace = json(opened).await;
    assert_eq!(workspace["base_sha"], main_head);
    let workspace_id = workspace["id"].as_str().unwrap().to_string();

    let written = call(
        &router,
        Method::PUT,
        &format!("/api/workspaces/{workspace_id}/file"),
        Some(serde_json::json!({ "path": "notes.txt", "content": "hello\n" })),
    )
    .await;
    assert_eq!(written.status(), StatusCode::OK);
    let published = call(
        &router,
        Method::POST,
        &format!("/api/workspaces/{workspace_id}/publish"),
        Some(serde_json::json!({ "title": "Add notes", "body": "Body" })),
    )
    .await;
    assert_eq!(published.status(), StatusCode::OK);
    let published = json(published).await;
    assert_eq!(
        published["pull_request_url"],
        "https://forge.test/acme/notes/pulls/1"
    );

    let opened = pull_requests.opened();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].base, "main");
    assert_eq!(opened[0].branch, published["branch"].as_str().unwrap());
    assert_eq!(git_rev_parse(&bare, "refs/heads/main").await, main_head);
}
