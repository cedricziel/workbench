//! Postgres container fixture for tests.
//!
//! Every test that touches storage gets its own container, so tests stay
//! isolated and parallel without a shared database or cleanup ordering. This is
//! compiled for this crate's tests and, behind the `test-support` feature, for
//! the integration test binaries of the other crates.

use testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, GenericImage, ImageExt};

/// Pinned so a schema change and a server major version never move together.
const IMAGE: &str = "postgres";
const TAG: &str = "17-alpine";

/// Caps how many containers run at once. Tests still get their own database, but
/// a full suite would otherwise keep dozens of Postgres instances alive and
/// eventually fail to start one or kill a connection mid-handshake.
static RUNNING: std::sync::LazyLock<std::sync::Arc<tokio::sync::Semaphore>> =
    std::sync::LazyLock::new(|| std::sync::Arc::new(tokio::sync::Semaphore::new(4)));

/// A running Postgres container. Dropping it removes the container.
pub struct TestDatabase {
    _permit: tokio::sync::OwnedSemaphorePermit,
    _container: ContainerAsync<GenericImage>,
    url: String,
}

impl TestDatabase {
    /// Starts a container and waits for Postgres to accept connections.
    ///
    /// # Panics
    ///
    /// Panics when Docker is unreachable or the container does not become
    /// healthy. A missing Docker is a broken test environment, not a test
    /// failure to swallow.
    pub async fn start() -> Self {
        let permit = std::sync::Arc::clone(&RUNNING)
            .acquire_owned()
            .await
            .expect("the container semaphore is never closed");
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
        let url = format!("postgres://workbench:workbench@127.0.0.1:{port}/workbench");
        wait_until_accepting(&url).await;
        Self {
            _permit: permit,
            _container: container,
            url,
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }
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
        .start()
        .await
}

/// The log line above fires twice: initdb starts a temporary server, prints it,
/// and shuts that server down before the real one starts. Waiting on the text
/// alone therefore returns too early, so the fixture proves a connection works
/// before handing the URL out.
async fn wait_until_accepting(url: &str) {
    use sqlx::Connection;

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
