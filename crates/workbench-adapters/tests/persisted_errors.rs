//! The real repository adapter wired into the factory: what a failed attempt
//! persists must be self-authored, never git's stderr.

use std::sync::Arc;
use std::time::Duration;
use workbench_adapters::LocalRepository;
use workbench_core::testing::{FakeAgent, FakeBuilder, FakeCheckRunner, FakeDeployer};
use workbench_core::{
    test_support::TestDatabase, Attempt, BoardStore, Factory, Paths, PostgresStore, Project, Stage,
    Store,
};

async fn wait_terminal(store: &dyn Store, id: uuid::Uuid) -> Attempt {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let attempt = store.get_attempt(id).await.unwrap().unwrap();
            if attempt.stage.is_terminal() {
                return attempt;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("attempt did not reach a terminal stage")
}

#[tokio::test]
async fn a_failed_clone_persists_a_self_authored_error_and_log() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path().join("data"));
    paths.create_all().unwrap();
    let db = TestDatabase::start().await;
    let store = Arc::new(PostgresStore::connect(db.url()).await.unwrap());
    let board: Arc<dyn BoardStore> = store.clone();
    let factory = Arc::new(Factory::new(
        store.clone(),
        board,
        Arc::new(LocalRepository::new(dir.path().join("repos"))),
        FakeAgent::new(),
        FakeBuilder::new(),
        FakeDeployer::new(),
        store.clone(),
        Arc::new(FakeCheckRunner),
        None,
        paths,
    ));

    let project = Project::new(
        "notes",
        "notes",
        "https://127.0.0.1:1/sk-ant-api03-XXXXXXXX.git",
    );
    store.insert_project(project.clone()).await.unwrap();
    let submitted = factory
        .submit_attempt(project.id, "add a page")
        .await
        .unwrap();
    let attempt = wait_terminal(store.as_ref(), submitted.id).await;

    assert_eq!(attempt.stage, Stage::Failed);
    let error = attempt.error.expect("a failed attempt records its error");
    let last_log = attempt
        .logs
        .last()
        .expect("a failed attempt logs")
        .message
        .clone();
    let sentence = "the project repository could not be cloned (git exited ";
    for persisted in [&error, &last_log] {
        assert!(persisted.contains(sentence), "{persisted}");
        for forbidden in ["127.0.0.1", "sk-ant", "http", "git clone failed"] {
            assert!(!persisted.contains(forbidden), "{forbidden}: {persisted}");
        }
    }
}
