pub mod chat;
pub mod mcp;
pub mod web;

use anyhow::Context;
use std::path::PathBuf;
use std::sync::Arc;
use workbench_adapters::{
    write_askpass_script, ForgejoRepository, LocalDeployer, LocalRepository, OpenAiChatModel,
    StaticBuilder, TemplateAgent,
};
use workbench_core::{Config, Factory, Repository, SqliteStore};

/// Composition root: everything the surfaces need, built once at startup.
///
/// HTTP, MCP, and the conversation share the same [`Factory`]; only this module
/// chooses adapters.
pub struct Server {
    pub factory: Arc<Factory>,
    pub deployments_dir: PathBuf,
    chat: Option<Arc<chat::ChatService>>,
}

impl Server {
    /// Reads configuration from the environment and builds the server.
    pub async fn build() -> anyhow::Result<Self> {
        Self::build_with_config(Config::from_env()?).await
    }

    /// Builds on an explicit configuration. Tests use this with
    /// [`Config::local`] so they never depend on process environment.
    pub async fn build_with_config(config: Config) -> anyhow::Result<Self> {
        let paths = config.paths();
        paths
            .create_all()
            .context("failed to create the workbench data directories")?;
        config.check_git()?;

        let db_path = paths.db_path();
        let store = Arc::new(
            SqliteStore::open(&db_path)
                .with_context(|| format!("failed to open {}", db_path.display()))?,
        );
        write_askpass_script(&paths.askpass_path())?;

        let repository: Arc<dyn Repository> = match config.forgejo() {
            Some(forgejo) => Arc::new(ForgejoRepository::new(forgejo, paths.askpass_path())?),
            None => Arc::new(LocalRepository::new(paths.repos_dir())),
        };
        let agent = Arc::new(TemplateAgent);
        let builder = Arc::new(StaticBuilder::new(paths.builds_dir()));
        let deployments_dir = paths.deployments_dir();
        let deployer = Arc::new(LocalDeployer::new(deployments_dir.clone()));

        let factory = Arc::new(Factory::new(
            store, repository, agent, builder, deployer, paths,
        ));
        factory.recover().await?;

        let chat = match config.model() {
            Some(model) => {
                let model = Arc::new(OpenAiChatModel::new(model)?);
                Some(Arc::new(chat::ChatService::new(
                    model,
                    Arc::clone(&factory),
                )))
            }
            None => None,
        };

        tracing::info!(
            deployments = %deployments_dir.display(),
            conversation = chat.is_some(),
            "workbench server initialized"
        );
        Ok(Self {
            factory,
            deployments_dir,
            chat,
        })
    }

    pub fn state(&self) -> web::AppState {
        web::AppState {
            factory: Arc::clone(&self.factory),
            deployments_dir: self.deployments_dir.clone(),
            chat: self.chat.clone(),
        }
    }

    pub fn router(&self) -> axum::Router {
        web::router(self.state())
    }
}
