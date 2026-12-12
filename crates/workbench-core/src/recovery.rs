use crate::domain::{Attempt, Stage};
use crate::ports::{Deployer, Store};
use crate::Result;

/// Error text stored on attempts that a restart interrupted.
pub const RESTART_REASON: &str = "attempt interrupted by restart";

/// Startup recovery: fail interrupted attempts, then point every project at its
/// newest deployed attempt. Returns the failed attempts so the board can settle
/// linked work items.
pub async fn recover(store: &dyn Store, deployer: &dyn Deployer) -> Result<Vec<Attempt>> {
    let failed = store.fail_running_attempts(RESTART_REASON).await?;
    if !failed.is_empty() {
        tracing::warn!(
            attempts = failed.len(),
            "marked interrupted attempts as failed"
        );
    }
    reconcile_deployments(store, deployer).await?;
    Ok(failed)
}

/// Makes each project's current pointer agree with the database: the newest
/// attempt that reports `deployed` wins, and projects without one lose their
/// pointer. This heals a crash between the deployment row and the pointer.
pub async fn reconcile_deployments(store: &dyn Store, deployer: &dyn Deployer) -> Result<()> {
    for project in store.list_projects().await? {
        let newest = store
            .list_attempts(project.id)
            .await?
            .into_iter()
            .find(|attempt| attempt.stage == Stage::Deployed && attempt.deployment.is_some());
        match newest.and_then(|attempt| attempt.deployment.map(|d| (attempt.id, d))) {
            Some((attempt, deployment)) => {
                deployer.activate(&project, attempt, &deployment).await?;
            }
            None => deployer.deactivate(&project).await?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Attempt, Deployment, Project};
    use crate::test_support::TestDatabase;
    use crate::testing::FakeDeployer;
    use crate::{Error, PostgresStore};
    use std::sync::Arc;

    fn project(slug: &str) -> Project {
        Project::with_org(
            uuid::Uuid::from_u128(1),
            "test",
            slug,
            slug,
            format!("file:///repos/{slug}.git"),
            crate::domain::RepositoryOrigin::Managed,
        )
    }

    fn deployment() -> Deployment {
        Deployment {
            url: "/apps/test/notes/".into(),
            target: "/data/deployments/x".into(),
            adapter: "local".into(),
            candidate: None,
        }
    }

    async fn setup() -> (TestDatabase, Arc<PostgresStore>) {
        let db = TestDatabase::start().await;
        let store = PostgresStore::connect(db.url()).await.unwrap();
        sqlx::query(
            "INSERT INTO orgs (id, slug, name, created_by, created_at, updated_at)
             VALUES ($1, 'test', 'Test', 'test', now(), now())",
        )
        .bind(uuid::Uuid::from_u128(1))
        .execute(store.pool())
        .await
        .unwrap();
        (db, Arc::new(store))
    }

    async fn deployed(store: &PostgresStore, project: &Project, prompt: &str) -> Attempt {
        let mut attempt = Attempt::new(project, prompt);
        attempt.stage = Stage::Deployed;
        attempt.deployment = Some(deployment());
        store.insert_attempt(attempt.clone()).await.unwrap();
        attempt
    }

    #[tokio::test]
    async fn missing_pointer_is_created_for_the_newest_deployed_attempt() {
        let (_db, store) = setup().await;
        let project = project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let older = deployed(store.as_ref(), &project, "older").await;
        let newer = deployed(store.as_ref(), &project, "newer").await;

        let deployer = FakeDeployer::new();
        reconcile_deployments(store.as_ref(), deployer.as_ref())
            .await
            .unwrap();
        assert_eq!(deployer.activated(), vec![newer.id]);
        assert_ne!(deployer.activated(), vec![older.id]);
        assert!(deployer.deactivated().is_empty());
    }

    #[tokio::test]
    async fn stale_pointer_is_replaced_by_the_newest_deployed_attempt() {
        let (_db, store) = setup().await;
        let project = project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let deployed_attempt = deployed(store.as_ref(), &project, "deployed").await;

        // Newest attempt failed: it must never become current.
        let mut failed = Attempt::new(&project, "failed");
        failed.stage = Stage::Failed;
        failed.error = Some("boom".into());
        store.insert_attempt(failed).await.unwrap();

        let deployer = FakeDeployer::new();
        reconcile_deployments(store.as_ref(), deployer.as_ref())
            .await
            .unwrap();
        assert_eq!(deployer.activated(), vec![deployed_attempt.id]);
    }

    #[tokio::test]
    async fn projects_without_a_deployed_attempt_lose_their_pointer() {
        let (_db, store) = setup().await;
        let project = project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let mut queued = Attempt::new(&project, "queued");
        queued.stage = Stage::Queued;
        store.insert_attempt(queued).await.unwrap();

        let deployer = FakeDeployer::new();
        reconcile_deployments(store.as_ref(), deployer.as_ref())
            .await
            .unwrap();
        assert!(deployer.activated().is_empty());
        assert_eq!(deployer.deactivated(), vec![project.id]);
    }

    #[tokio::test]
    async fn recovery_fails_interrupted_attempts_before_reconciling() {
        let (_db, store) = setup().await;
        let project = project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let deployed_attempt = deployed(store.as_ref(), &project, "deployed").await;
        let mut interrupted = Attempt::new(&project, "interrupted");
        interrupted.stage = Stage::Generating;
        store.insert_attempt(interrupted.clone()).await.unwrap();

        let deployer = FakeDeployer::new();
        let failed = recover(store.as_ref(), deployer.as_ref()).await.unwrap();
        assert_eq!(failed.len(), 1);
        let loaded = store.get_attempt(interrupted.id).await.unwrap().unwrap();
        assert_eq!(loaded.stage, Stage::Failed);
        assert_eq!(deployer.activated(), vec![deployed_attempt.id]);
    }

    #[tokio::test]
    async fn reconciliation_propagates_deployer_errors() {
        struct Failing;
        #[async_trait::async_trait]
        impl Deployer for Failing {
            fn name(&self) -> &'static str {
                "failing"
            }
            async fn stage(
                &self,
                _: &crate::domain::Artifact,
                _: &Project,
                _: crate::domain::AttemptId,
            ) -> Result<Deployment> {
                Err(Error::Deploy("stage".into()))
            }
            async fn activate(
                &self,
                _: &Project,
                _: crate::domain::AttemptId,
                _: &Deployment,
            ) -> Result<()> {
                Err(Error::Deploy("activate rejected".into()))
            }
            async fn deactivate(&self, _: &Project) -> Result<()> {
                Err(Error::Deploy("deactivate rejected".into()))
            }
        }

        let (_db, store) = setup().await;
        let project = project("notes");
        store.insert_project(project.clone()).await.unwrap();
        deployed(store.as_ref(), &project, "deployed").await;

        let err = reconcile_deployments(store.as_ref(), &Failing)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Deploy(_)));
    }
}
