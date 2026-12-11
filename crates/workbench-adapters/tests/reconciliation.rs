use std::path::{Path, PathBuf};
use workbench_adapters::LocalDeployer;
use workbench_core::{
    reconcile_deployments, test_support::TestDatabase, AppSpec, Artifact, Attempt, AttemptId,
    Deployer, OciDigest, OciImageDescriptor, PostgresStore, Project, Stage, Store,
};

fn artifact(dir: &Path, content: &str) -> Artifact {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("index.html"), content).unwrap();
    Artifact {
        dir: dir.to_path_buf(),
        image: OciImageDescriptor {
            repository: "local/static".into(),
            digest: OciDigest::parse(format!("sha256:{}", "c".repeat(64))).unwrap(),
            app_spec: AppSpec::default(),
        },
    }
}

fn pointer_path(deployments: &Path, project: &Project) -> PathBuf {
    deployments.join(project.id.to_string()).join("current")
}

#[tokio::test]
async fn reconciliation_repairs_actual_deployment_pointers() {
    let dir = tempfile::tempdir().unwrap();
    let deployments = dir.path().join("deployments");
    let db = TestDatabase::start().await;
    let store = PostgresStore::connect(db.url()).await.unwrap();
    let deployer = LocalDeployer::new(&deployments);

    let org = store
        .create_org(Some("Test"), "test", "test")
        .await
        .unwrap();
    let project = Project::with_org(
        org.id,
        &org.slug,
        "notes",
        "notes",
        "file:///repos/notes.git",
        workbench_core::RepositoryOrigin::Managed,
    );
    store.insert_project(project.clone()).await.unwrap();

    let older = AttemptId::new_v4();
    let newer = AttemptId::new_v4();
    for (attempt, content) in [(older, "older"), (newer, "newer")] {
        let artifact = artifact(&dir.path().join(format!("artifact-{attempt}")), content);
        let deployment = deployer.stage(&artifact, &project, attempt).await.unwrap();
        let mut record = Attempt::new(&project, content);
        record.id = attempt;
        record.stage = Stage::Deployed;
        record.deployment = Some(deployment);
        store.insert_attempt(record).await.unwrap();
    }

    // No pointer at all: reconciliation creates one for the newest deployment.
    reconcile_deployments(&store, &deployer).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(pointer_path(&deployments, &project)).unwrap(),
        newer.to_string()
    );

    // Stale pointer to the older version: reconciliation moves it forward.
    std::fs::write(pointer_path(&deployments, &project), older.to_string()).unwrap();
    reconcile_deployments(&store, &deployer).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(pointer_path(&deployments, &project)).unwrap(),
        newer.to_string()
    );
    assert_eq!(
        std::fs::read_to_string(
            deployments
                .join(project.id.to_string())
                .join(older.to_string())
                .join("index.html")
        )
        .unwrap(),
        "older"
    );

    // A project without a deployed attempt loses its pointer.
    let empty = Project::with_org(
        org.id,
        &org.slug,
        "empty",
        "empty",
        "file:///repos/empty.git",
        workbench_core::RepositoryOrigin::Managed,
    );
    store.insert_project(empty.clone()).await.unwrap();
    store
        .insert_attempt(Attempt::new(&empty, "queued"))
        .await
        .unwrap();
    std::fs::create_dir_all(deployments.join(empty.id.to_string())).unwrap();
    std::fs::write(pointer_path(&deployments, &empty), older.to_string()).unwrap();
    reconcile_deployments(&store, &deployer).await.unwrap();
    assert!(!pointer_path(&deployments, &empty).exists());
}
