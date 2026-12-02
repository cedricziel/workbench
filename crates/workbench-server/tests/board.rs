mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::json;

#[tokio::test]
async fn a_new_project_starts_with_the_default_board() {
    let (server, _dir, _db) = common::test_server().await;
    let router = server.router();
    let project = create_project(&router, Some("Board Shop")).await;
    let project_id = project["id"].as_str().unwrap();

    let response = call(
        &router,
        Method::GET,
        &format!("/api/projects/{project_id}/board"),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let board = json(response).await;
    let stages = board["stages"].as_array().expect("stages");
    assert_eq!(stages.len(), 3);
    assert_eq!(stages[0]["name"], "Backlog");
    assert_eq!(stages[1]["name"], "In progress");
    assert_eq!(stages[2]["name"], "Done");
    assert_eq!(stages[1]["auto_start"], true);
    assert_eq!(stages[1]["on_success_stage_id"], stages[2]["id"]);
    assert_eq!(stages[1]["max_retries"], 3);
}

#[tokio::test]
async fn a_card_moves_through_the_board_and_auto_starts() {
    let (server, _dir, _db) = common::test_server().await;
    let router = server.router();
    let project = create_project(&router, Some("Flow Shop")).await;
    let project_id = project["id"].as_str().unwrap().to_string();

    let board = json(
        call(
            &router,
            Method::GET,
            &format!("/api/projects/{project_id}/board"),
            None,
        )
        .await,
    )
    .await;
    let backlog = board["stages"][0]["id"].as_str().unwrap().to_string();
    let progress = board["stages"][1]["id"].as_str().unwrap().to_string();
    let done = board["stages"][2]["id"].as_str().unwrap().to_string();

    let created = call(
        &router,
        Method::POST,
        &format!("/api/projects/{project_id}/work-items"),
        Some(json!({
            "board_stage_id": backlog,
            "title": "Add a menu",
            "description": "a menu page",
            "priority": "urgent",
            "labels": ["ui", "ui", "menu"],
        })),
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let card = json(created).await;
    let item_id = card["id"].as_str().unwrap().to_string();
    assert_eq!(card["priority"], "urgent");
    assert_eq!(card["labels"], json!(["ui", "menu"]));

    let moved = call(
        &router,
        Method::POST,
        &format!("/api/projects/{project_id}/work-items/{item_id}/move"),
        Some(json!({ "board_stage_id": progress })),
    )
    .await;
    assert_eq!(moved.status(), StatusCode::OK);

    let board = json(
        call(
            &router,
            Method::GET,
            &format!("/api/projects/{project_id}/board"),
            None,
        )
        .await,
    )
    .await;
    let card = &board["stages"][1]["items"][0];
    assert_eq!(card["id"], item_id);
    let attempt_id = card["latest_attempt"]["id"]
        .as_str()
        .expect("auto-start attempt")
        .to_string();

    let attempt = wait_for_deployed(&server.factory, uuid(&json!(attempt_id))).await;
    assert_eq!(
        attempt.work_item_id.map(|id| id.to_string()).as_deref(),
        Some(item_id.as_str())
    );

    let board = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let board = json(
                call(
                    &router,
                    Method::GET,
                    &format!("/api/projects/{project_id}/board"),
                    None,
                )
                .await,
            )
            .await;
            if board["stages"][2]["items"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["id"] == item_id))
            {
                return board;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("success route did not settle");
    assert_eq!(board["stages"][1]["items"].as_array().unwrap().len(), 0);
    let card = &board["stages"][2]["items"][0];
    assert_eq!(card["id"], item_id);
    assert_eq!(card["latest_attempt"]["stage"], "deployed");
    assert_eq!(board["stages"][2]["id"], done);
}

#[tokio::test]
async fn stage_edits_reject_cycles_and_non_empty_deletes() {
    let (server, _dir, _db) = common::test_server().await;
    let router = server.router();
    let project = create_project(&router, Some("Rules Shop")).await;
    let project_id = project["id"].as_str().unwrap().to_string();
    let board = json(
        call(
            &router,
            Method::GET,
            &format!("/api/projects/{project_id}/board"),
            None,
        )
        .await,
    )
    .await;
    let backlog = board["stages"][0]["id"].as_str().unwrap().to_string();
    let progress = board["stages"][1]["id"].as_str().unwrap().to_string();

    let route = call(
        &router,
        Method::PATCH,
        &format!("/api/projects/{project_id}/stages/{backlog}"),
        Some(json!({ "on_success_stage_id": progress })),
    )
    .await;
    assert_eq!(route.status(), StatusCode::OK);

    let cycle = call(
        &router,
        Method::PATCH,
        &format!("/api/projects/{project_id}/stages/{progress}"),
        Some(json!({ "on_success_stage_id": backlog })),
    )
    .await;
    assert_eq!(cycle.status(), StatusCode::CONFLICT);
    assert!(json(cycle).await["error"]
        .as_str()
        .unwrap()
        .contains("cycle"));

    let created = call(
        &router,
        Method::POST,
        &format!("/api/projects/{project_id}/work-items"),
        Some(json!({ "board_stage_id": backlog, "title": "Keep me" })),
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);

    let refused = call(
        &router,
        Method::DELETE,
        &format!("/api/projects/{project_id}/stages/{backlog}"),
        None,
    )
    .await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn overview_reports_running_and_live_projects() {
    let (server, _dir, _db) = common::test_server().await;
    let router = server.router();
    create_project(&router, Some("Overview Shop")).await;

    let response = call(&router, Method::GET, "/api/overview", None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let overview = json(response).await;
    let projects = overview["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0]["slug"], "overview-shop");
    assert_eq!(projects[0]["stages"].as_array().unwrap().len(), 3);
    assert_eq!(projects[0]["running"], 0);
    assert_eq!(projects[0]["needs_attention"], 0);
}
