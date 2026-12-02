use crate::auth::{Session, SessionStore};
use crate::domain::{Attempt, AttemptId, Counts, LogLine, Project, ProjectId, Stage};
use crate::ports::Store;
use crate::{Error, Result};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rusqlite::types::Type;
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const USER_VERSION: i64 = 2;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS projects (
  seq            INTEGER PRIMARY KEY AUTOINCREMENT,
  id             TEXT NOT NULL UNIQUE,
  slug           TEXT NOT NULL UNIQUE,
  name           TEXT NOT NULL,
  repository_url TEXT NOT NULL,
  url            TEXT NOT NULL,
  created_at     TEXT NOT NULL,
  updated_at     TEXT NOT NULL,
  deleted_at     TEXT
);

CREATE TABLE IF NOT EXISTS attempts (
  seq         INTEGER PRIMARY KEY AUTOINCREMENT,
  id          TEXT NOT NULL UNIQUE,
  project_id  TEXT NOT NULL REFERENCES projects(id),
  name        TEXT NOT NULL,
  prompt      TEXT NOT NULL,
  stage       TEXT NOT NULL,
  logs        TEXT NOT NULL,
  error       TEXT,
  deployment  TEXT,
  created_at  TEXT NOT NULL,
  updated_at  TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS attempts_by_project ON attempts(project_id, seq DESC);

CREATE TABLE IF NOT EXISTS sessions (
  token_hash   TEXT PRIMARY KEY,
  subject      TEXT NOT NULL,
  username     TEXT NOT NULL,
  email        TEXT,
  display_name TEXT,
  groups       TEXT NOT NULL,
  id_token     TEXT,
  created_at   TEXT NOT NULL,
  expires_at   TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS sessions_by_expiry ON sessions(expires_at);
"#;

/// SQLite-backed store. One mutexed connection is enough for a handful of
/// writes per attempt; every call hops to a blocking thread.
pub struct SqliteStore {
    conn: Arc<Mutex<Connection>>,
    path: PathBuf,
}

impl SqliteStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(&path).map_err(db_err)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA synchronous = NORMAL;",
        )
        .map_err(db_err)?;

        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(db_err)?;
        match version {
            0 => {
                conn.execute_batch(SCHEMA).map_err(db_err)?;
                conn.pragma_update(None, "user_version", USER_VERSION)
                    .map_err(db_err)?;
            }
            USER_VERSION => conn.execute_batch(SCHEMA).map_err(db_err)?,
            other => {
                return Err(Error::Store(format!(
                    "unsupported database user_version {other} at {}; use a fresh data directory",
                    path.display()
                )));
            }
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            path,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    async fn with_conn<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let mut guard = conn
                .lock()
                .map_err(|_| Error::Store("database mutex poisoned".into()))?;
            f(&mut guard)
        })
        .await
        .map_err(|err| Error::Store(format!("database task failed: {err}")))?
    }
}

#[async_trait]
impl Store for SqliteStore {
    async fn insert_project(&self, project: Project) -> Result<()> {
        self.with_conn(move |conn| {
            conn.execute(
                "INSERT INTO projects
                 (id, slug, name, repository_url, url, created_at, updated_at, deleted_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    project.id.to_string(),
                    project.slug,
                    project.name,
                    project.repository_url,
                    project.url,
                    project.created_at,
                    project.updated_at,
                    project.deleted_at,
                ],
            )
            .map_err(constraint_err)?;
            Ok(())
        })
        .await
    }

    async fn get_project(&self, id: ProjectId) -> Result<Option<Project>> {
        self.with_conn(move |conn| {
            conn.query_row(
                "SELECT id, slug, name, repository_url, url, created_at, updated_at, deleted_at
                 FROM projects WHERE id = ?1 AND deleted_at IS NULL",
                params![id.to_string()],
                project_from_row,
            )
            .optional()
            .map_err(db_err)
        })
        .await
    }

    async fn get_project_by_slug(&self, slug: &str) -> Result<Option<Project>> {
        let slug = slug.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                "SELECT id, slug, name, repository_url, url, created_at, updated_at, deleted_at
                 FROM projects WHERE slug = ?1 AND deleted_at IS NULL",
                params![slug],
                project_from_row,
            )
            .optional()
            .map_err(db_err)
        })
        .await
    }

    async fn list_projects(&self) -> Result<Vec<Project>> {
        self.with_conn(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, slug, name, repository_url, url, created_at, updated_at, deleted_at
                     FROM projects WHERE deleted_at IS NULL ORDER BY seq DESC",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map([], project_from_row)
                .map_err(db_err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(db_err)?;
            Ok(rows)
        })
        .await
    }

    async fn update_project(&self, project: Project) -> Result<bool> {
        self.with_conn(move |conn| {
            let changed = conn
                .execute(
                    "UPDATE projects SET name = ?1, updated_at = ?2
                     WHERE id = ?3 AND deleted_at IS NULL",
                    params![project.name, project.updated_at, project.id.to_string(),],
                )
                .map_err(db_err)?;
            Ok(changed == 1)
        })
        .await
    }

    async fn soft_delete_project(&self, id: ProjectId, deleted_at: DateTime<Utc>) -> Result<bool> {
        self.with_conn(move |conn| {
            let changed = conn
                .execute(
                    "UPDATE projects SET deleted_at = ?1, updated_at = ?1
                     WHERE id = ?2 AND deleted_at IS NULL",
                    params![deleted_at, id.to_string()],
                )
                .map_err(db_err)?;
            Ok(changed == 1)
        })
        .await
    }

    async fn touch_project(&self, id: ProjectId) -> Result<()> {
        self.with_conn(move |conn| {
            conn.execute(
                "UPDATE projects SET updated_at = ?1 WHERE id = ?2",
                params![Utc::now(), id.to_string()],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .await
    }

    async fn insert_attempt(&self, attempt: Attempt) -> Result<()> {
        self.with_conn(move |conn| {
            let logs = encode_json(&attempt.logs)?;
            let deployment = encode_optional_json(&attempt.deployment)?;
            conn.execute(
                "INSERT INTO attempts
                 (id, project_id, name, prompt, stage, logs, error, deployment, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    attempt.id.to_string(),
                    attempt.project_id.to_string(),
                    attempt.name,
                    attempt.prompt,
                    attempt.stage.as_str(),
                    logs,
                    attempt.error,
                    deployment,
                    attempt.created_at,
                    attempt.updated_at,
                ],
            )
            .map_err(constraint_err)?;
            Ok(())
        })
        .await
    }

    async fn get_attempt(&self, id: AttemptId) -> Result<Option<Attempt>> {
        self.with_conn(move |conn| {
            conn.query_row(
                "SELECT a.id, a.project_id, a.name, a.prompt, a.stage, a.logs, a.error,
                        a.deployment, a.created_at, a.updated_at
                 FROM attempts a
                 JOIN projects p ON p.id = a.project_id
                 WHERE a.id = ?1 AND p.deleted_at IS NULL",
                params![id.to_string()],
                attempt_from_row,
            )
            .optional()
            .map_err(db_err)
        })
        .await
    }

    async fn list_attempts(&self, project: ProjectId) -> Result<Vec<Attempt>> {
        self.with_conn(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, project_id, name, prompt, stage, logs, error, deployment,
                            created_at, updated_at
                     FROM attempts WHERE project_id = ?1 ORDER BY seq DESC",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(params![project.to_string()], attempt_from_row)
                .map_err(db_err)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(db_err)?;
            Ok(rows)
        })
        .await
    }

    async fn update_attempt(&self, attempt: Attempt) -> Result<()> {
        self.with_conn(move |conn| {
            let logs = encode_json(&attempt.logs)?;
            let deployment = encode_optional_json(&attempt.deployment)?;
            conn.execute(
                "UPDATE attempts
                 SET name = ?1, prompt = ?2, stage = ?3, logs = ?4, error = ?5,
                     deployment = ?6, updated_at = ?7
                 WHERE id = ?8",
                params![
                    attempt.name,
                    attempt.prompt,
                    attempt.stage.as_str(),
                    logs,
                    attempt.error,
                    deployment,
                    attempt.updated_at,
                    attempt.id.to_string(),
                ],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .await
    }

    async fn fail_non_terminal_attempts(&self, reason: &str) -> Result<usize> {
        let reason = reason.to_string();
        self.with_conn(move |conn| {
            let tx = conn.transaction().map_err(db_err)?;
            let pending: Vec<(String, String)> = {
                let mut stmt = tx
                    .prepare(
                        "SELECT id, logs FROM attempts
                         WHERE stage NOT IN ('deployed', 'failed')",
                    )
                    .map_err(db_err)?;
                let rows = stmt
                    .query_map([], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })
                    .map_err(db_err)?
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(db_err)?;
                rows
            };

            let now = Utc::now();
            for (id, logs) in &pending {
                let mut logs: Vec<LogLine> = decode_json(logs).map_err(db_err)?;
                logs.push(LogLine {
                    at: now,
                    message: format!("failed: {reason}"),
                });
                let logs = encode_json(&logs)?;
                tx.execute(
                    "UPDATE attempts SET stage = 'failed', error = ?1, logs = ?2, updated_at = ?3
                     WHERE id = ?4",
                    params![reason, logs, now, id],
                )
                .map_err(db_err)?;
            }
            tx.commit().map_err(db_err)?;
            Ok(pending.len())
        })
        .await
    }

    async fn counts(&self) -> Result<Counts> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT
                   (SELECT COUNT(*) FROM projects WHERE deleted_at IS NULL),
                   (SELECT COUNT(*) FROM attempts a
                    JOIN projects p ON p.id = a.project_id
                    WHERE p.deleted_at IS NULL)",
                [],
                |row| {
                    Ok(Counts {
                        projects: row.get(0)?,
                        attempts: row.get(1)?,
                    })
                },
            )
            .map_err(db_err)
        })
        .await
    }
}

#[async_trait]
impl SessionStore for SqliteStore {
    async fn insert_session(&self, session: Session) -> Result<()> {
        self.with_conn(move |conn| {
            let groups = encode_json(&session.identity.groups)?;
            conn.execute(
                "INSERT INTO sessions
                 (token_hash, subject, username, email, display_name, groups, id_token,
                  created_at, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    session.token_hash,
                    session.identity.subject,
                    session.identity.username,
                    session.identity.email,
                    session.identity.display_name,
                    groups,
                    session.id_token,
                    session.created_at,
                    session.expires_at,
                ],
            )
            .map_err(constraint_err)?;
            Ok(())
        })
        .await
    }

    async fn get_session(&self, token_hash: &str) -> Result<Option<Session>> {
        let token_hash = token_hash.to_string();
        self.with_conn(move |conn| {
            conn.query_row(
                "SELECT token_hash, subject, username, email, display_name, groups, id_token,
                        created_at, expires_at
                 FROM sessions WHERE token_hash = ?1",
                params![token_hash],
                session_from_row,
            )
            .optional()
            .map_err(db_err)
        })
        .await
    }

    async fn delete_session(&self, token_hash: &str) -> Result<()> {
        let token_hash = token_hash.to_string();
        self.with_conn(move |conn| {
            conn.execute(
                "DELETE FROM sessions WHERE token_hash = ?1",
                params![token_hash],
            )
            .map_err(db_err)?;
            Ok(())
        })
        .await
    }

    async fn prune_expired_sessions(&self, now: DateTime<Utc>) -> Result<usize> {
        self.with_conn(move |conn| {
            conn.execute("DELETE FROM sessions WHERE expires_at <= ?1", params![now])
                .map_err(db_err)
        })
        .await
    }
}

fn session_from_row(row: &Row<'_>) -> rusqlite::Result<Session> {
    let groups: String = row.get(5)?;
    Ok(Session {
        token_hash: row.get(0)?,
        identity: crate::auth::Identity {
            subject: row.get(1)?,
            username: row.get(2)?,
            email: row.get(3)?,
            display_name: row.get(4)?,
            groups: decode_json(&groups)?,
        },
        id_token: row.get(6)?,
        created_at: row.get(7)?,
        expires_at: row.get(8)?,
    })
}

fn project_from_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: parse_uuid(row.get(0)?)?,
        slug: row.get(1)?,
        name: row.get(2)?,
        repository_url: row.get(3)?,
        url: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
        deleted_at: row.get(7)?,
    })
}

fn attempt_from_row(row: &Row<'_>) -> rusqlite::Result<Attempt> {
    let stage: String = row.get(4)?;
    let logs: String = row.get(5)?;
    let deployment: Option<String> = row.get(7)?;
    Ok(Attempt {
        id: parse_uuid(row.get(0)?)?,
        project_id: parse_uuid(row.get(1)?)?,
        name: row.get(2)?,
        prompt: row.get(3)?,
        stage: parse_stage(&stage)?,
        logs: decode_json(&logs)?,
        error: row.get(6)?,
        deployment: deployment.map(|raw| decode_json(&raw)).transpose()?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

fn parse_uuid(raw: String) -> rusqlite::Result<Uuid> {
    Uuid::parse_str(&raw)
        .map_err(|err| rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(err)))
}

fn parse_stage(value: &str) -> rusqlite::Result<Stage> {
    Stage::parse(value).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown attempt stage {value:?}"),
            )),
        )
    })
}

fn encode_json<T: serde::Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|err| Error::Store(format!("json encode failed: {err}")))
}

fn encode_optional_json<T: serde::Serialize>(value: &Option<T>) -> Result<Option<String>> {
    value.as_ref().map(encode_json).transpose()
}

fn decode_json<T: serde::de::DeserializeOwned>(raw: &str) -> rusqlite::Result<T> {
    serde_json::from_str(raw)
        .map_err(|err| rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(err)))
}

fn db_err(err: rusqlite::Error) -> Error {
    Error::Store(err.to_string())
}

fn constraint_err(err: rusqlite::Error) -> Error {
    match &err {
        rusqlite::Error::SqliteFailure(inner, _)
            if inner.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            Error::Store(format!("database constraint violated: {err}"))
        }
        _ => db_err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{AppKind, Deployment};
    use std::time::Duration;

    fn project(slug: &str) -> Project {
        Project::new(slug, slug, format!("file:///repos/{slug}.git"))
    }

    async fn store() -> (tempfile::TempDir, SqliteStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteStore::open(dir.path().join("workbench.db")).unwrap();
        (dir, store)
    }

    fn sqlite(path: &Path) -> Connection {
        Connection::open(path).unwrap()
    }

    #[tokio::test]
    async fn open_configures_pragmas_and_reopens_the_same_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workbench.db");
        let store = SqliteStore::open(&path).unwrap();
        let conn = sqlite(&path);
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, USER_VERSION);
        drop(store);

        let reopened = SqliteStore::open(&path).unwrap();
        assert_eq!(reopened.counts().await.unwrap().projects, 0);
    }

    #[tokio::test]
    async fn rejects_an_unsupported_user_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workbench.db");
        {
            let conn = sqlite(&path);
            conn.pragma_update(None, "user_version", 99i64).unwrap();
        }
        let err = match SqliteStore::open(&path) {
            Ok(_) => panic!("unsupported user_version was accepted"),
            Err(err) => err,
        };
        assert!(matches!(err, Error::Store(_)));
        assert!(err.to_string().contains("fresh data directory"), "{err}");
    }

    #[tokio::test]
    async fn project_round_trips_every_field() {
        let (_dir, store) = store().await;
        let project = project("coffee-shop");
        store.insert_project(project.clone()).await.unwrap();

        let by_id = store.get_project(project.id).await.unwrap().unwrap();
        let by_slug = store
            .get_project_by_slug("coffee-shop")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(by_id.slug, by_slug.slug);
        assert_eq!(by_id.repository_url, project.repository_url);
        assert_eq!(by_id.url, "/apps/projects/coffee-shop/");
        assert_eq!(by_id.created_at, project.created_at);
        assert_eq!(by_id.updated_at, project.updated_at);

        assert!(store
            .get_project(uuid::Uuid::new_v4())
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn project_lists_newest_first_even_for_same_millisecond_inserts() {
        let (_dir, store) = store().await;
        let mut first = project("first");
        let mut second = project("second");
        let same = Utc::now();
        for project in [&mut first, &mut second] {
            project.created_at = same;
            project.updated_at = same;
            store.insert_project(project.clone()).await.unwrap();
        }
        let listed = store.list_projects().await.unwrap();
        assert_eq!(listed[0].slug, "second");
        assert_eq!(listed[1].slug, "first");
    }

    #[tokio::test]
    async fn duplicate_slug_is_a_store_error() {
        let (_dir, store) = store().await;
        let first = project("notes");
        store.insert_project(first.clone()).await.unwrap();
        let mut duplicate = project("notes");
        duplicate.id = uuid::Uuid::new_v4();
        let err = store.insert_project(duplicate).await.unwrap_err();
        assert!(matches!(err, Error::Store(_)), "{err:?}");
        assert!(err.to_string().contains("constraint"), "{err}");
    }

    #[tokio::test]
    async fn touch_project_advances_updated_at_only() {
        let (_dir, store) = store().await;
        let project = project("notes");
        store.insert_project(project.clone()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
        store.touch_project(project.id).await.unwrap();
        let touched = store.get_project(project.id).await.unwrap().unwrap();
        assert!(touched.updated_at > project.updated_at);
        assert_eq!(touched.created_at, project.created_at);
    }

    fn deployment() -> Deployment {
        Deployment {
            url: "/apps/projects/notes/".into(),
            target: "/data/deployments/project/attempt".into(),
            adapter: "local".into(),
        }
    }

    #[tokio::test]
    async fn deployed_attempt_round_trips_logs_and_deployment() {
        let (_dir, store) = store().await;
        let project = project("notes");
        store.insert_project(project.clone()).await.unwrap();

        let mut attempt = Attempt::new(&project, "add a page");
        attempt.log("generating");
        attempt.log("deploying");
        attempt.stage = Stage::Deployed;
        attempt.deployment = Some(deployment());
        store.insert_attempt(attempt.clone()).await.unwrap();

        let loaded = store.get_attempt(attempt.id).await.unwrap().unwrap();
        assert_eq!(loaded.logs.len(), 3);
        assert_eq!(loaded.logs[0].message, "attempt queued");
        assert_eq!(loaded.logs[2].message, "deploying");
        assert_eq!(
            loaded.deployment.as_ref().unwrap().url,
            "/apps/projects/notes/"
        );
        assert!(loaded.error.is_none());
    }

    #[tokio::test]
    async fn failed_attempt_round_trips_a_null_deployment() {
        let (_dir, store) = store().await;
        let project = project("notes");
        store.insert_project(project.clone()).await.unwrap();

        let mut attempt = Attempt::new(&project, "add a page");
        attempt.stage = Stage::Failed;
        attempt.error = Some("build failed: boom".into());
        attempt.log("failed: build failed: boom");
        store.insert_attempt(attempt.clone()).await.unwrap();

        let loaded = store.get_attempt(attempt.id).await.unwrap().unwrap();
        assert_eq!(loaded.stage, Stage::Failed);
        assert!(loaded.deployment.is_none());
        assert_eq!(loaded.error.as_deref(), Some("build failed: boom"));
    }

    #[tokio::test]
    async fn attempts_are_listed_per_project_newest_first() {
        let (_dir, store) = store().await;
        let first_project = project("first");
        let second_project = project("second");
        store.insert_project(first_project.clone()).await.unwrap();
        store.insert_project(second_project.clone()).await.unwrap();

        let old = Attempt::new(&first_project, "one");
        let new = Attempt::new(&first_project, "two");
        let other = Attempt::new(&second_project, "three");
        store.insert_attempt(old.clone()).await.unwrap();
        store.insert_attempt(new.clone()).await.unwrap();
        store.insert_attempt(other.clone()).await.unwrap();

        let listed = store.list_attempts(first_project.id).await.unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, new.id);
        assert_eq!(listed[1].id, old.id);
        assert_eq!(
            store.list_attempts(second_project.id).await.unwrap().len(),
            1
        );
    }

    #[tokio::test]
    async fn update_attempt_replaces_mutable_fields() {
        let (_dir, store) = store().await;
        let project = project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let mut attempt = Attempt::new(&project, "add a page");
        store.insert_attempt(attempt.clone()).await.unwrap();

        attempt.stage = Stage::Building;
        attempt.log("building");
        store.update_attempt(attempt.clone()).await.unwrap();
        let loaded = store.get_attempt(attempt.id).await.unwrap().unwrap();
        assert_eq!(loaded.stage, Stage::Building);
        assert_eq!(loaded.logs.len(), 2);
        assert_eq!(loaded.updated_at, attempt.updated_at);
    }

    #[tokio::test]
    async fn recovery_fails_only_non_terminal_attempts() {
        let (_dir, store) = store().await;
        let project = project("notes");
        store.insert_project(project.clone()).await.unwrap();

        let mut queued = Attempt::new(&project, "queued");
        queued.stage = Stage::Queued;
        let mut generating = Attempt::new(&project, "generating");
        generating.stage = Stage::Generating;
        let mut deployed = Attempt::new(&project, "deployed");
        deployed.stage = Stage::Deployed;
        deployed.deployment = Some(deployment());
        let mut failed = Attempt::new(&project, "failed");
        failed.stage = Stage::Failed;
        failed.error = Some("earlier failure".into());

        for attempt in [&queued, &generating, &deployed, &failed] {
            store.insert_attempt(attempt.clone()).await.unwrap();
        }

        let changed = store
            .fail_non_terminal_attempts("attempt interrupted by restart")
            .await
            .unwrap();
        assert_eq!(changed, 2);

        let queued = store.get_attempt(queued.id).await.unwrap().unwrap();
        assert_eq!(queued.stage, Stage::Failed);
        assert_eq!(
            queued.error.as_deref(),
            Some("attempt interrupted by restart")
        );
        assert_eq!(queued.logs.len(), 2);
        assert!(queued.logs[1].message.contains("interrupted by restart"));

        let generating = store.get_attempt(generating.id).await.unwrap().unwrap();
        assert_eq!(generating.stage, Stage::Failed);
        assert_eq!(generating.logs.len(), 2);

        let deployed = store.get_attempt(deployed.id).await.unwrap().unwrap();
        assert_eq!(deployed.stage, Stage::Deployed);
        assert_eq!(deployed.logs.len(), 1);
        assert!(deployed.deployment.is_some());

        let failed = store.get_attempt(failed.id).await.unwrap().unwrap();
        assert_eq!(failed.stage, Stage::Failed);
        assert_eq!(failed.error.as_deref(), Some("earlier failure"));
        assert_eq!(failed.logs.len(), 1);

        assert_eq!(
            store
                .fail_non_terminal_attempts("second restart")
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn rename_project_updates_name_and_timestamp_only() {
        let (_dir, store) = store().await;
        let mut project = project("notes");
        store.insert_project(project.clone()).await.unwrap();

        project.name = "Notes Pro".into();
        project.updated_at = Utc::now();
        assert!(store.update_project(project.clone()).await.unwrap());

        let loaded = store.get_project(project.id).await.unwrap().unwrap();
        assert_eq!(loaded.name, "Notes Pro");
        assert_eq!(loaded.slug, "notes");
        assert_eq!(loaded.url, project.url);
        assert_eq!(loaded.repository_url, project.repository_url);
        assert_eq!(loaded.updated_at, project.updated_at);
    }

    #[tokio::test]
    async fn soft_delete_hides_projects_and_their_attempts() {
        let (_dir, store) = store().await;
        let live = project("live");
        let deleted = project("deleted");
        store.insert_project(live.clone()).await.unwrap();
        store.insert_project(deleted.clone()).await.unwrap();

        let live_attempt = Attempt::new(&live, "live");
        let deleted_attempt = Attempt::new(&deleted, "deleted");
        store.insert_attempt(live_attempt.clone()).await.unwrap();
        store.insert_attempt(deleted_attempt.clone()).await.unwrap();

        let deleted_at = Utc::now();
        assert!(store
            .soft_delete_project(deleted.id, deleted_at)
            .await
            .unwrap());
        assert!(!store
            .soft_delete_project(deleted.id, Utc::now())
            .await
            .unwrap());

        assert!(store.get_project(deleted.id).await.unwrap().is_none());
        assert!(store
            .get_project_by_slug("deleted")
            .await
            .unwrap()
            .is_none());
        let listed = store.list_projects().await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, live.id);

        assert!(store
            .get_attempt(deleted_attempt.id)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store.list_attempts(deleted.id).await.unwrap().len(),
            1,
            "attempt listing itself is not filtered; callers resolve the project first"
        );
        assert!(store.get_attempt(live_attempt.id).await.unwrap().is_some());

        let counts = store.counts().await.unwrap();
        assert_eq!(
            counts,
            Counts {
                projects: 1,
                attempts: 1
            }
        );
    }

    #[tokio::test]
    async fn counts_track_inserts_and_recovery() {
        let (_dir, store) = store().await;
        let project = project("notes");
        store.insert_project(project.clone()).await.unwrap();
        let attempt = Attempt::new(&project, "one");
        store.insert_attempt(attempt).await.unwrap();

        let counts = store.counts().await.unwrap();
        assert_eq!(
            counts,
            Counts {
                projects: 1,
                attempts: 1
            }
        );

        let inflight = Attempt::new(&project, "two");
        store.insert_attempt(inflight).await.unwrap();
        store
            .fail_non_terminal_attempts("attempt interrupted by restart")
            .await
            .unwrap();
        assert_eq!(
            store.counts().await.unwrap(),
            Counts {
                projects: 1,
                attempts: 2
            }
        );
    }

    #[tokio::test]
    async fn app_kind_is_still_serializable_in_manifests() {
        // Guards the manifest shape shared with adapters.
        let manifest = crate::domain::Manifest {
            name: "notes".into(),
            kind: AppKind::Static,
            entry: "index.html".into(),
            description: None,
        };
        assert!(serde_json::to_string(&manifest).unwrap().contains("static"));
    }

    fn session(token_hash: &str, expires_at: DateTime<Utc>) -> Session {
        Session {
            token_hash: token_hash.to_string(),
            identity: crate::auth::Identity {
                subject: "sub-1".into(),
                username: "alice".into(),
                email: Some("alice@example.test".into()),
                display_name: Some("Alice".into()),
                groups: vec!["admins".into()],
            },
            id_token: Some("id-token".into()),
            created_at: Utc::now(),
            expires_at,
        }
    }

    #[tokio::test]
    async fn sessions_round_trip_and_survive_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workbench.db");
        let store = SqliteStore::open(&path).unwrap();
        store
            .insert_session(session("hash-1", Utc::now() + chrono::Duration::hours(1)))
            .await
            .unwrap();
        drop(store);

        let reopened = SqliteStore::open(&path).unwrap();
        let stored = reopened
            .get_session("hash-1")
            .await
            .unwrap()
            .expect("session survives reopen");
        assert_eq!(stored.identity.username, "alice");
        assert_eq!(stored.identity.groups, ["admins"]);
        assert_eq!(stored.id_token.as_deref(), Some("id-token"));

        reopened.delete_session("hash-1").await.unwrap();
        assert!(reopened.get_session("hash-1").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn expired_sessions_are_pruned() {
        let (_dir, store) = store().await;
        let now = Utc::now();
        store
            .insert_session(session("expired", now - chrono::Duration::minutes(1)))
            .await
            .unwrap();
        store
            .insert_session(session("live", now + chrono::Duration::minutes(1)))
            .await
            .unwrap();

        assert_eq!(store.prune_expired_sessions(now).await.unwrap(), 1);
        assert!(store.get_session("expired").await.unwrap().is_none());
        assert!(store.get_session("live").await.unwrap().is_some());
    }
}
