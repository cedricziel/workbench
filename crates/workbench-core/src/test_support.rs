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

/// A running Postgres container. Dropping it removes the container.
pub struct TestDatabase {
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
        let container = GenericImage::new(IMAGE, TAG)
            .with_wait_for(WaitFor::message_on_stderr(
                "database system is ready to accept connections",
            ))
            .with_exposed_port(5432.tcp())
            .with_env_var("POSTGRES_USER", "workbench")
            .with_env_var("POSTGRES_PASSWORD", "workbench")
            .with_env_var("POSTGRES_DB", "workbench")
            .start()
            .await
            .expect("a Postgres container should start; is Docker running?");
        let port = container
            .get_host_port_ipv4(5432.tcp())
            .await
            .expect("the container should publish its port");
        Self {
            _container: container,
            url: format!("postgres://workbench:workbench@127.0.0.1:{port}/workbench"),
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}
