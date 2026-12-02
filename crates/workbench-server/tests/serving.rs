mod common;

use std::path::PathBuf;

use axum::http::{header, Method, StatusCode};
use common::*;
use workbench_server::Server;

async fn deployed_project() -> (Server, tempfile::TempDir, String, PathBuf) {
    let (server, dir) = test_server().await;
    let router = server.router();
    let project = create_project(&router, Some("coffee-shop")).await;
    let project_id = project["id"].as_str().unwrap().to_string();
    assert_eq!(project["url"], "/apps/projects/coffee-shop/");

    let attempt = submit_attempt(
        &router,
        &project_id,
        "a landing page for a coffee shop in Lisbon",
    )
    .await;
    wait_for_deployed(server.factory.as_ref(), uuid(&attempt["id"])).await;

    let version = current_version_dir(&server.deployments_dir, &project_id).await;
    (server, dir, project_id, version)
}

#[tokio::test]
async fn serves_the_deployed_index_and_nested_files() {
    let (server, _dir, _project_id, version) = deployed_project().await;
    let router = server.router();

    let redirect = call(&router, Method::GET, "/apps/projects/coffee-shop", None).await;
    assert_eq!(redirect.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(
        redirect.headers()[header::LOCATION],
        "/apps/projects/coffee-shop/"
    );

    let index = call(&router, Method::GET, "/apps/projects/coffee-shop/", None).await;
    assert_eq!(index.status(), StatusCode::OK);
    assert!(index.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/html"));
    let body = text(index).await;
    assert!(body.contains("a landing page for a coffee shop in Lisbon"));

    tokio::fs::create_dir_all(version.join("assets"))
        .await
        .unwrap();
    tokio::fs::write(version.join("assets/app.js"), "console.log('hi');\n")
        .await
        .unwrap();
    tokio::fs::create_dir_all(version.join("docs"))
        .await
        .unwrap();
    tokio::fs::write(version.join("docs/index.html"), "<p>docs</p>")
        .await
        .unwrap();

    let script = call(
        &router,
        Method::GET,
        "/apps/projects/coffee-shop/assets/app.js",
        None,
    )
    .await;
    assert_eq!(script.status(), StatusCode::OK);
    assert_eq!(
        script.headers()[header::CONTENT_TYPE],
        "text/javascript; charset=utf-8"
    );
    assert_eq!(text(script).await, "console.log('hi');\n");

    let nested_index = call(
        &router,
        Method::GET,
        "/apps/projects/coffee-shop/docs/",
        None,
    )
    .await;
    assert_eq!(nested_index.status(), StatusCode::OK);
    assert_eq!(text(nested_index).await, "<p>docs</p>");

    let missing = call(
        &router,
        Method::GET,
        "/apps/projects/coffee-shop/nope.txt",
        None,
    )
    .await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn rejects_traversal_and_symlink_escapes() {
    let (server, dir, _project_id, version) = deployed_project().await;
    let router = server.router();

    // A file just outside the version tree that must never be served.
    let secret = dir.path().join("secret.txt");
    tokio::fs::write(&secret, "top secret").await.unwrap();

    for uri in [
        "/apps/projects/coffee-shop/../secret.txt",
        "/apps/projects/coffee-shop/%2e%2e/secret.txt",
        "/apps/projects/coffee-shop/..%2Fsecret.txt",
        "/apps/projects/coffee-shop//etc/passwd",
    ] {
        let response = call(&router, Method::GET, uri, None).await;
        assert_eq!(
            response.status(),
            StatusCode::NOT_FOUND,
            "{uri} must not be served"
        );
    }

    #[cfg(unix)]
    {
        let link = version.join("leak.txt");
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        let response = call(
            &router,
            Method::GET,
            "/apps/projects/coffee-shop/leak.txt",
            None,
        )
        .await;
        assert_eq!(
            response.status(),
            StatusCode::NOT_FOUND,
            "a symlink escaping the version tree must not be served"
        );
    }
}

#[tokio::test]
async fn unknown_slugs_and_missing_pointers_are_not_found() {
    let (server, _dir) = test_server().await;
    let router = server.router();

    let unknown = call(&router, Method::GET, "/apps/projects/nope/", None).await;
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);

    let unknown_asset = call(&router, Method::GET, "/apps/projects/nope/app.js", None).await;
    assert_eq!(unknown_asset.status(), StatusCode::NOT_FOUND);

    // A project exists but has no deployed attempt yet.
    let project = create_project(&router, Some("draft")).await;
    assert_eq!(project["url"], "/apps/projects/draft/");
    let not_deployed = call(&router, Method::GET, "/apps/projects/draft/", None).await;
    assert_eq!(not_deployed.status(), StatusCode::NOT_FOUND);

    let health = json(call(&router, Method::GET, "/api/health", None).await).await;
    assert_eq!(health["projects"], 1);
}
