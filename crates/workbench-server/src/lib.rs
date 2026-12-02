pub mod auth;
pub mod chat;
pub mod mcp;
pub mod web;

use anyhow::Context;
use std::path::PathBuf;
use std::sync::Arc;
use workbench_adapters::{
    write_askpass_script, ForgejoRepository, LocalDeployer, LocalRepository, OidcProvider,
    OpenAiChatModel, StaticBuilder, TemplateAgent,
};
use workbench_core::{
    AuthService, BearerAuthenticator, BoardStore, Config, ConversationStore, Factory,
    PostgresStore, Repository, SessionAuthenticator, SessionStore, Store,
};

/// Composition root: everything the surfaces need, built once at startup.
///
/// HTTP, MCP, and the conversation share the same [`Factory`]; only this module
/// chooses adapters.
pub struct Server {
    pub factory: Arc<Factory>,
    pub deployments_dir: PathBuf,
    chat: Option<Arc<chat::ChatService>>,
    conversations: Arc<dyn ConversationStore>,
    auth: Option<Arc<AuthService>>,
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

        let store = Arc::new(
            PostgresStore::connect(config.database_url())
                .await
                .context("failed to open the workbench database")?,
        );
        let sessions: Arc<dyn SessionStore> = store.clone();
        let board: Arc<dyn BoardStore> = store.clone();
        let conversations: Arc<dyn ConversationStore> = store.clone();
        let store: Arc<dyn Store> = store;
        write_askpass_script(&paths.askpass_path())?;

        let auth = match config.auth() {
            Some(auth_config) => {
                let provider = Arc::new(OidcProvider::new(auth_config.oidc())?);
                let bearer = Arc::new(BearerAuthenticator::new(auth_config.api_tokens().to_vec()));
                let session = Arc::new(SessionAuthenticator::new(Arc::clone(&sessions)));
                let service = Arc::new(AuthService::new(
                    provider,
                    sessions,
                    vec![bearer, session],
                    auth_config.session_ttl(),
                    auth_config.cookie_secure(),
                ));
                service
                    .prune_sessions()
                    .await
                    .context("failed to prune expired sessions")?;
                Some(service)
            }
            None => None,
        };

        let repository: Arc<dyn Repository> = match config.forgejo() {
            Some(forgejo) => Arc::new(ForgejoRepository::new(forgejo, paths.askpass_path())?),
            None => Arc::new(LocalRepository::new(paths.repos_dir())),
        };
        let agent = Arc::new(TemplateAgent);
        let builder = Arc::new(StaticBuilder::new(paths.builds_dir()));
        let deployments_dir = paths.deployments_dir();
        let deployer = Arc::new(LocalDeployer::new(deployments_dir.clone()));

        let mut factory = Factory::new(store, board, repository, agent, builder, deployer, paths);
        factory.set_concurrency(config.concurrency());
        let factory = Arc::new(factory);
        factory.recover().await?;
        // Queued attempts survive a restart, so dispatch has to start even when
        // nothing new is submitted.
        factory.start_dispatch();

        let chat = match config.model() {
            Some(model) => {
                let model = Arc::new(OpenAiChatModel::new(model)?);
                Some(Arc::new(chat::ChatService::new(
                    model,
                    Arc::clone(&factory),
                    Arc::clone(&conversations),
                )))
            }
            None => None,
        };

        tracing::info!(
            deployments = %deployments_dir.display(),
            conversation = chat.is_some(),
            authentication = auth.as_ref().map(|auth| auth.provider_name()),
            "workbench server initialized"
        );
        Ok(Self {
            factory,
            deployments_dir,
            chat,
            conversations,
            auth,
        })
    }

    pub fn conversations(&self) -> Arc<dyn ConversationStore> {
        Arc::clone(&self.conversations)
    }

    pub fn state(&self) -> web::AppState {
        web::AppState {
            factory: Arc::clone(&self.factory),
            deployments_dir: self.deployments_dir.clone(),
            chat: self.chat.clone(),
            conversations: Arc::clone(&self.conversations),
            auth: self.auth.clone(),
        }
    }

    pub fn router(&self) -> axum::Router {
        web::router(self.state())
    }
}
