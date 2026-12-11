//! Postgres container fixture for tests.
//!
//! One container serves a whole test process and every test gets a database of
//! its own. Starting a container costs seconds, creating a database costs
//! milliseconds, so sharing the container keeps tests parallel and isolated
//! without paying that cost per test. This is compiled for this crate's tests
//! and, behind the `test-support` feature, for the integration test binaries of
//! the other crates.
//!
//! Set `WORKBENCH_TEST_POSTGRES_URL` to a database URL on a running server,
//! such as `postgres://workbench@127.0.0.1:5432/postgres`, to skip the
//! container. Tests create their databases on that server, so the role needs
//! `CREATEDB`. A server outlives the test processes, so each test drops its
//! database when it finishes, and each session drops leftovers from crashed or
//! killed runs once they are fifteen minutes old.

use sqlx::Connection;
use std::sync::{Arc, LazyLock, Weak};
use testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, GenericImage, ImageExt};
use uuid::Uuid;

/// Pinned so a schema change and a server major version never move together.
const IMAGE: &str = "postgres";
const TAG: &str = "17-alpine";

/// Headroom for a whole test binary running on every core, each test with its
/// own pool. The default of 100 is close enough to be worth raising.
const MAX_CONNECTIONS: u32 = 300;

const EXTERNAL_URL: &str = "WORKBENCH_TEST_POSTGRES_URL";

/// Test databases on an external server older than this are leftovers from
/// finished sessions. The margin keeps a concurrent session's fresh databases.
const STALE_AFTER_SECS: u64 = 900;

/// The container every test in this process shares. The strong reference lives
/// in the `TestDatabase`s, so the last one to drop takes the container with it
/// and a finished test binary leaves nothing behind.
static SESSION: LazyLock<tokio::sync::Mutex<Weak<Session>>> =
    LazyLock::new(|| tokio::sync::Mutex::new(Weak::new()));

struct Session {
    /// Held for as long as the session lives; dropping it removes the
    /// container. `None` when the tests use an external server.
    _container: Option<ContainerAsync<GenericImage>>,
    /// The server URL without a database, e.g. `postgres://user:password@host:port`.
    base_url: String,
    /// The database Postgres creates itself, used to create the others.
    maintenance: String,
}

impl Session {
    async fn start() -> Self {
        if let Ok(maintenance) = std::env::var(EXTERNAL_URL) {
            let base_url = maintenance
                .rsplit_once('/')
                .unwrap_or_else(|| panic!("{EXTERNAL_URL} must name a database"))
                .0
                .to_string();
            wait_until_accepting(&maintenance).await;
            drop_stale_databases(&maintenance).await;
            return Self {
                _container: None,
                base_url,
                maintenance,
            };
        }
        let container = match start_container().await {
            Ok(container) => container,
            // A busy Docker daemon occasionally refuses a create request.
            // One retry separates that from a real environment problem.
            Err(first) => {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                start_container().await.unwrap_or_else(|second| {
                    panic!(
                        "a Postgres container should start; is Docker running? {first} / {second}"
                    )
                })
            }
        };
        let port = container
            .get_host_port_ipv4(5432.tcp())
            .await
            .expect("the container should publish its port");
        let base_url = format!("postgres://workbench:workbench@127.0.0.1:{port}");
        let maintenance = format!("{base_url}/workbench");
        wait_until_accepting(&maintenance).await;
        Self {
            _container: Some(container),
            base_url,
            maintenance,
        }
    }
}

/// A database of its own on the process-wide container.
pub struct TestDatabase {
    /// Held so the container outlives every test using it.
    _session: Arc<Session>,
    name: String,
    url: String,
}

impl TestDatabase {
    /// Creates an empty database for one test.
    ///
    /// # Panics
    ///
    /// Panics when Docker is unreachable or the container does not become
    /// healthy. A missing Docker is a broken test environment, not a test
    /// failure to swallow.
    pub async fn start() -> Self {
        let session = shared_session().await;
        let name = format!("test_{}_{}", unix_now(), Uuid::new_v4().simple());
        // The identifier is generated here, and Postgres has no bind parameter
        // for one. Connect per call rather than keeping a pool: every test runs
        // on its own runtime, and a pool is tied to the runtime that made it.
        let mut admin = sqlx::PgConnection::connect(&session.maintenance)
            .await
            .expect("the shared container accepts connections");
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE DATABASE \"{name}\"")))
            .execute(&mut admin)
            .await
            .unwrap_or_else(|err| panic!("creating {name} on the shared container: {err}"));
        let _ = admin.close().await;
        let url = format!("{}/{}", session.base_url, name);
        Self {
            _session: session,
            name,
            url,
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for TestDatabase {
    /// A container takes its databases along when it stops; an external server
    /// keeps them, so each test drops its own. The drop runs on a thread with its
    /// own runtime because `Drop` cannot await and the test's runtime may be
    /// shutting down. Failures are ignored: the session sweep catches leftovers.
    fn drop(&mut self) {
        if self._session._container.is_some() {
            return;
        }
        let maintenance = self._session.maintenance.clone();
        let name = std::mem::take(&mut self.name);
        let _ = std::thread::spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            runtime.block_on(async {
                if let Ok(mut admin) = sqlx::PgConnection::connect(&maintenance).await {
                    let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
                        "DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"
                    )))
                    .execute(&mut admin)
                    .await;
                    let _ = admin.close().await;
                }
            });
        })
        .join();
    }
}

/// Returns the process-wide container, starting it on the first call. The lock
/// covers startup so concurrent callers share one container instead of racing
/// to start one each.
async fn shared_session() -> Arc<Session> {
    let mut slot = SESSION.lock().await;
    if let Some(session) = slot.upgrade() {
        return session;
    }
    let session = Arc::new(Session::start().await);
    *slot = Arc::downgrade(&session);
    session
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

/// The creation time a test database carries in its name, `test_<secs>_<uuid>`.
fn created_at(name: &str) -> Option<u64> {
    let (secs, uuid) = name.strip_prefix("test_")?.split_once('_')?;
    (uuid.len() == 32).then_some(())?;
    secs.parse().ok()
}

/// Drops test databases older than [`STALE_AFTER_SECS`]. Failures are ignored:
/// another session may be dropping the same database, and a leftover costs
/// disk, not correctness.
async fn drop_stale_databases(maintenance: &str) {
    let Ok(mut admin) = sqlx::PgConnection::connect(maintenance).await else {
        return;
    };
    let names: Vec<String> =
        sqlx::query_scalar("SELECT datname FROM pg_database WHERE datname LIKE 'test\\_%'")
            .fetch_all(&mut admin)
            .await
            .unwrap_or_default();
    let cutoff = unix_now().saturating_sub(STALE_AFTER_SECS);
    for name in names {
        if created_at(&name).is_some_and(|created| created < cutoff) {
            let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
                "DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"
            )))
            .execute(&mut admin)
            .await;
        }
    }
    let _ = admin.close().await;
}

async fn start_container(
) -> Result<ContainerAsync<GenericImage>, testcontainers::TestcontainersError> {
    GenericImage::new(IMAGE, TAG)
        .with_wait_for(WaitFor::message_on_stderr(
            "database system is ready to accept connections",
        ))
        .with_exposed_port(5432.tcp())
        .with_env_var("POSTGRES_USER", "workbench")
        .with_env_var("POSTGRES_PASSWORD", "workbench")
        .with_env_var("POSTGRES_DB", "workbench")
        .with_cmd([
            "postgres".to_string(),
            "-c".to_string(),
            format!("max_connections={MAX_CONNECTIONS}"),
        ])
        .start()
        .await
}

/// The log line above fires twice: initdb starts a temporary server, prints it,
/// and shuts that server down before the real one starts. Waiting on the text
/// alone therefore returns too early, so the fixture proves a connection works
/// before handing the URL out.
async fn wait_until_accepting(url: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let mut last = "no attempt completed".to_string();
    while std::time::Instant::now() < deadline {
        // A pool handshake can block for its acquire timeout, which would spend
        // the whole window in two attempts. Connect directly and bound each try.
        match tokio::time::timeout(
            std::time::Duration::from_secs(5),
            sqlx::PgConnection::connect(url),
        )
        .await
        {
            Ok(Ok(connection)) => {
                let _ = connection.close().await;
                return;
            }
            Ok(Err(err)) => last = err.to_string(),
            Err(_) => last = "connection attempt timed out".to_string(),
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    panic!("Postgres never accepted connections within 120s: {last}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_cleanup_reads_only_timestamped_test_names() {
        let uuid = Uuid::new_v4().simple().to_string();
        assert_eq!(
            created_at(&format!("test_1700000000_{uuid}")),
            Some(1_700_000_000)
        );
        assert_eq!(created_at(&format!("test_{uuid}")), None);
        assert_eq!(created_at("test_1700000000_short"), None);
        assert_eq!(created_at("workbench"), None);
    }

    /// The point of the fixture: separate rows, one container.
    #[tokio::test]
    async fn databases_are_isolated_on_one_container() {
        let first = TestDatabase::start().await;
        let second = TestDatabase::start().await;

        assert_ne!(first.url(), second.url());
        assert_eq!(server_of(first.url()), server_of(second.url()));

        for database in [&first, &second] {
            let connection = sqlx::PgConnection::connect(database.url())
                .await
                .expect("each database is reachable");
            let _ = connection.close().await;
        }
    }

    #[tokio::test]
    async fn an_external_server_loses_the_database_when_the_test_ends() {
        if std::env::var(EXTERNAL_URL).is_err() {
            return;
        }
        let database = TestDatabase::start().await;
        let name = database
            .url()
            .rsplit_once('/')
            .expect("a path")
            .1
            .to_string();
        let maintenance = database._session.maintenance.clone();
        drop(database);

        let mut admin = sqlx::PgConnection::connect(&maintenance)
            .await
            .expect("the server accepts connections");
        let remaining: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM pg_database WHERE datname = $1")
                .bind(&name)
                .fetch_one(&mut admin)
                .await
                .expect("pg_database is readable");
        let _ = admin.close().await;
        assert_eq!(
            remaining, 0,
            "{name} should be dropped with its TestDatabase"
        );
    }

    fn server_of(url: &str) -> &str {
        url.rsplit_once('/').expect("a database URL has a path").0
    }
}
