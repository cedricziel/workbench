pub mod config;
pub mod domain;
pub mod error;
mod factory;
pub mod ports;
pub mod recovery;
pub mod store;
#[cfg(test)]
pub(crate) mod testing;
pub mod util;

pub use config::{
    check_git_available, check_git_available_with_path, Config, ForgejoConfig, Paths,
    DEFAULT_DATA_DIR, DEFAULT_REPO_PREFIX,
};
pub use domain::{
    allocate_slug, app_url, slugify, AppKind, Artifact, Attempt, AttemptId, Counts, Deployment,
    GeneratedProject, GenerationRequest, LogLine, Manifest, Project, ProjectId, Stage,
    MAX_SLUG_LEN,
};
pub use error::{Error, Result};
pub use factory::Factory;
pub use ports::{Agent, Builder, Deployer, Repository, Store};
pub use recovery::{reconcile_deployments, recover, RESTART_REASON};
pub use store::SqliteStore;
