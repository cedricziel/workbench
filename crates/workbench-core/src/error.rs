use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("job not found: {0}")]
    NotFound(Uuid),
    #[error("agent failed: {0}")]
    Agent(String),
    #[error("build failed: {0}")]
    Build(String),
    #[error("deploy failed: {0}")]
    Deploy(String),
    #[error("store failed: {0}")]
    Store(String),
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
