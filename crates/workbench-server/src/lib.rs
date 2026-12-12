pub mod auth;
pub mod build_info;
pub mod chat;
pub mod discovery;
pub mod mcp;
pub mod relay;
pub mod telemetry;
pub mod web;

use anyhow::Context;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use workbench_adapters::{
    write_askpass_script, CargoChecker, DeterministicReconciler, DockerSandbox,
    DockerSandboxConfig, ForgejoClient, ForgejoPullRequests, ForgejoRepository, ForgejoWebhook,
    GitWorkspace, GithubClient, GithubWebhook, LocalDeployer, LocalRepository, ModelSpecWriter,
    OidcProvider, OpenAiChatModel, OpenAiCompatibleGateway, OpencodeAgent,
    PassthroughCustomerTranslator, StaticBuilder, TemplateAgent, TemplateSpecWriter,
    DEFAULT_CHECK_TIMEOUT,
};
use workbench_core::{
    Actor, AgentRunner, AuthService, BoardStore, ChatModel, Config, ConversationStore, EventStore,
    Factory, Forge, ForgeClient, HmacAttemptCredentialVerifier, ModelGateway, PostgresStore,
    PublicView, PullRequests, Repository, Sandbox, SandboxLimits, SessionAuthenticator,
    SessionStore, SpecWriter, Store, WebhookProvider,
};

/// Composition root: everything the surfaces need, built once at startup.
///
/// HTTP, MCP, and the conversation share the same [`Factory`]; only this module
/// chooses adapters.
pub struct Server {
    pub factory: Arc<Factory>,
    pub deployments_dir: PathBuf,
    artifacts_dir: PathBuf,
    artifact_max_bytes: usize,
    chat: Option<Arc<chat::ChatService>>,
    conversations: Arc<dyn ConversationStore>,
    auth: Option<Arc<AuthService>>,
    operator_group: Option<String>,
    store: Arc<dyn Store>,
    webhooks: Vec<Arc<dyn WebhookProvider>>,
    tasks: rmcp::task_manager::TaskManager,
    relay: Arc<relay::Relay>,
    console_html: Arc<str>,
}

impl Server {
    /// Reads configuration from the environment and builds the server.
    pub async fn build() -> anyhow::Result<Self> {
        Self::build_with_config(Config::from_env()?).await
    }

    /// Builds on an explicit configuration. Tests use this with
    /// [`Config::local`] so they never depend on process environment.
    pub async fn build_with_config(config: Config) -> anyhow::Result<Self> {
        Self::build_with_config_and_pull_requests(config, None).await
    }

    /// Builds with an explicit pull-request adapter. Production derives one
    /// from the Forgejo configuration; tests inject a fake.
    #[doc(hidden)]
    pub async fn build_with_config_and_pull_requests(
        config: Config,
        pull_requests: Option<Arc<dyn PullRequests>>,
    ) -> anyhow::Result<Self> {
        Self::build_with_config_and_pull_requests_and_dispatch(config, pull_requests, true).await
    }

    /// Builds a server without starting the in-process dispatcher.
    ///
    /// This is intended for worker API integration tests, where dispatching
    /// queued attempts would race with the worker lease request.
    #[doc(hidden)]
    pub async fn build_without_dispatch_for_tests(config: Config) -> anyhow::Result<Self> {
        Self::build_with_config_and_pull_requests_and_dispatch(config, None, false).await
    }

    async fn build_with_config_and_pull_requests_and_dispatch(
        config: Config,
        pull_requests: Option<Arc<dyn PullRequests>>,
        start_dispatch: bool,
    ) -> anyhow::Result<Self> {
        workbench_core::skills::validate_builtin_catalog()
            .context("the embedded built-in skills are invalid; refusing to serve")?;
        let paths = config.paths();
        paths
            .create_all()
            .context("failed to create the workbench data directories")?;
        config.check_git()?;

        let store_budgets = store_budget_limits(&config);
        let store = Arc::new(
            PostgresStore::connect_with_limits(
                config.database_url(),
                config.discovery_limits(),
                store_budgets,
            )
            .await
            .context("failed to open the workbench database")?,
        );
        let sessions: Arc<dyn SessionStore> = store.clone();
        let board: Arc<dyn BoardStore> = store.clone();
        let conversations: Arc<dyn ConversationStore> = store.clone();
        let event_store: Arc<dyn EventStore> = store.clone();
        let store: Arc<dyn Store> = store;
        let (model_gateway, model_gateway_verifier) = match config.model_gateway() {
            Some(gateway) => (
                Some(Arc::new(OpenAiCompatibleGateway::new(
                    gateway.base_url(),
                    gateway.provider(),
                    gateway.model(),
                    gateway.api_key(),
                    config.model_gateway_timeout(),
                    Arc::clone(&store),
                )?) as Arc<dyn ModelGateway>),
                Some(Arc::new(HmacAttemptCredentialVerifier::with_max_lifetime(
                    gateway.signing_secret().as_bytes().to_vec(),
                    std::time::Duration::from_secs(
                        workbench_core::SANDBOX_CREDENTIAL_LIFETIME_SECS,
                    ),
                )?)),
            ),
            None => (None, None),
        };
        write_askpass_script(&paths.askpass_path())?;

        let auth = match config.auth() {
            Some(auth_config) => {
                let provider = Arc::new(OidcProvider::new(auth_config.oidc())?);
                let session = Arc::new(SessionAuthenticator::new(Arc::clone(&sessions)));
                let service = Arc::new(AuthService::new(
                    provider,
                    sessions,
                    vec![session],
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
            Some(forgejo) => Arc::new(
                ForgejoRepository::new(forgejo, paths.askpass_path())?
                    .with_factory_repository(config.factory_repository()),
            ),
            None => Arc::new(LocalRepository::new(paths.repos_dir())),
        };
        let pull_requests: Option<Arc<dyn PullRequests>> = match pull_requests {
            Some(pull_requests) => Some(pull_requests),
            None => match config.forgejo() {
                Some(forgejo) => Some(Arc::new(ForgejoPullRequests::new(forgejo)?)),
                None => None,
            },
        };
        let agent: Arc<dyn workbench_core::Agent> = if config.sandboxed_agent() {
            let sandbox_config = DockerSandboxConfig::from_env()
                .context("sandboxed coding agent requires valid Docker sandbox settings")?;
            let sandbox = Arc::new(
                DockerSandbox::new(sandbox_config)
                    .context("failed to configure the Docker sandbox")?,
            );
            sandbox.reap_leftovers().await;
            sandbox
                .check_runtime()
                .await
                .context("configured sandbox runtime is unavailable")?;
            let gateway = config
                .model_gateway()
                .context("sandboxed coding agent requires a model gateway")?;
            let verifier = model_gateway_verifier
                .clone()
                .context("sandboxed coding agent requires the gateway signing verifier")?;
            let limits = SandboxLimits::new(
                2_000,
                4 * 1024 * 1024 * 1024,
                10 * 1024 * 1024 * 1024,
                256,
                std::time::Duration::from_secs(workbench_core::DEFAULT_SANDBOX_WALL_CLOCK_SECS),
                50 * 1024 * 1024,
                10_000,
            )
            .context("invalid coding-agent sandbox resource limits")?;
            Arc::new(OpencodeAgent::new(
                sandbox as Arc<dyn Sandbox>,
                verifier,
                config
                    .model_gateway_agent_url()
                    .expect("validated in config"),
                gateway.provider(),
                gateway.model(),
                limits,
            )?)
        } else {
            Arc::new(TemplateAgent)
        };
        let builder = Arc::new(StaticBuilder::new(paths.builds_dir()));
        let deployments_dir = paths.deployments_dir();
        let artifacts_dir = paths.artifacts_dir();
        let artifact_max_bytes = config.artifact_max_bytes();
        let artifact_retention_days = config.artifact_retention_days();
        let deployer = Arc::new(LocalDeployer::new(deployments_dir.clone()));

        let mut webhooks: Vec<Arc<dyn WebhookProvider>> = Vec::new();
        if let Some(webhooks_config) = config.webhooks() {
            if let Some(forgejo) = webhooks_config.forgejo() {
                webhooks.push(Arc::new(ForgejoWebhook::new(forgejo)));
            }
            if let Some(github) = webhooks_config.github() {
                webhooks.push(Arc::new(GithubWebhook::new(github)));
            }
        }

        let model: Option<Arc<dyn ChatModel>> = match config.model() {
            Some(model) => Some(Arc::new(OpenAiChatModel::new(model)?)),
            None => None,
        };
        let spec_writer: Arc<dyn SpecWriter> = match model.as_ref() {
            Some(model) => Arc::new(ModelSpecWriter::new(Arc::clone(model))),
            None => Arc::new(TemplateSpecWriter),
        };

        let mut forges: HashMap<Forge, Arc<dyn ForgeClient>> = HashMap::new();
        if let Some(forgejo) = config.forgejo() {
            if config
                .webhooks()
                .and_then(|webhooks| webhooks.forgejo())
                .is_some()
            {
                forges.insert(Forge::Forgejo, Arc::new(ForgejoClient::new(forgejo)?));
            }
        }
        if let Some(github) = config.webhooks().and_then(|webhooks| webhooks.github()) {
            forges.insert(Forge::Github, Arc::new(GithubClient::new(github)?));
        }

        let runner = match (&model, config.webhooks()) {
            (Some(model), Some(webhooks_config)) => {
                let workspace = Arc::new(GitWorkspace::new(
                    config.forgejo(),
                    webhooks_config.github(),
                    paths.askpass_path(),
                ));
                Some(Arc::new(AgentRunner::new(
                    Arc::clone(model),
                    workspace,
                    forges,
                    paths.runs_dir(),
                    config.run_timeout(),
                )))
            }
            _ => None,
        };

        let mut factory = Factory::new(
            Arc::clone(&store),
            board,
            repository,
            agent,
            spec_writer,
            builder,
            deployer,
            Arc::clone(&conversations),
            Arc::new(CargoChecker::new(DEFAULT_CHECK_TIMEOUT)),
            pull_requests,
            paths,
            Arc::new(PassthroughCustomerTranslator),
        )
        .with_reconciler(Arc::new(DeterministicReconciler))
        .with_events(event_store, runner);
        if let Some(secret) = config.customer_link_secret() {
            factory = factory.with_customer_link_secret(secret)?;
        }
        if let (Some(gateway), Some(verifier)) =
            (model_gateway.clone(), model_gateway_verifier.clone())
        {
            factory = factory.with_model_gateway(gateway, verifier);
        }
        factory.set_public_view(PublicView::new(config.forgejo()));
        factory.set_concurrency(config.concurrency());
        let factory = Arc::new(factory);
        factory.recover().await?;
        cleanup_worker_artifacts(&factory, &artifacts_dir, artifact_retention_days).await;
        let cleanup_factory = Arc::clone(&factory);
        let cleanup_artifacts_dir = artifacts_dir.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(60 * 60));
            loop {
                interval.tick().await;
                cleanup_worker_artifacts(
                    &cleanup_factory,
                    &cleanup_artifacts_dir,
                    artifact_retention_days,
                )
                .await;
            }
        });
        // Queued attempts survive a restart, so dispatch has to start even when
        // nothing new is submitted.
        if start_dispatch {
            factory.start_dispatch();
        }

        let chat = model.map(|model| {
            Arc::new(chat::ChatService::new(
                model,
                Arc::clone(&factory),
                Arc::clone(&conversations),
            ))
        });

        tracing::info!(
            deployments = %deployments_dir.display(),
            conversation = chat.is_some(),
            authentication = auth.as_ref().map(|auth| auth.provider_name()),
            webhooks = webhooks.len(),
            "workbench server initialized"
        );
        Ok(Self {
            factory,
            deployments_dir,
            artifacts_dir,
            artifact_max_bytes,
            chat,
            conversations,
            auth,
            operator_group: config.operator_group().map(str::to_string),
            store: Arc::clone(&store),
            webhooks,
            tasks: rmcp::task_manager::TaskManager::new(),
            relay: Arc::new(relay::Relay::default()),
            console_html: web::console_html(&telemetry::TelemetryConfig::default()).into(),
        })
    }

    /// Enables the browser telemetry relay and console handoff for `config`.
    pub fn with_telemetry(mut self, config: &telemetry::TelemetryConfig) -> Self {
        self.relay = Arc::new(relay::Relay::new(config));
        self.console_html = web::console_html(config).into();
        self
    }

    pub fn conversations(&self) -> Arc<dyn ConversationStore> {
        Arc::clone(&self.conversations)
    }

    pub async fn stdio_actor(&self) -> anyhow::Result<Actor> {
        let subject = std::env::var("WORKBENCH_STDIO_SUBJECT")
            .context("WORKBENCH_STDIO_SUBJECT is required for the MCP stdio transport")?;
        Ok(self.store.actor_for_subject(&subject, &subject).await?)
    }

    pub fn state(&self) -> web::AppState {
        web::AppState {
            factory: Arc::clone(&self.factory),
            deployments_dir: self.deployments_dir.clone(),
            artifact_dir: self.artifacts_dir.clone(),
            artifact_max_bytes: self.artifact_max_bytes,
            chat: self.chat.clone(),
            conversations: Arc::clone(&self.conversations),
            auth: self.auth.clone(),
            operator_group: self.operator_group.clone(),
            store: Arc::clone(&self.store),
            webhooks: self.webhooks.clone(),
            tasks: self.tasks.clone(),
            relay: Arc::clone(&self.relay),
            console_html: Arc::clone(&self.console_html),
        }
    }

    pub fn router(&self) -> axum::Router {
        web::router(self.state())
    }
}

async fn cleanup_worker_artifacts(factory: &Factory, artifacts_dir: &Path, retention_days: i64) {
    let Some(retention) = chrono::Duration::try_days(retention_days) else {
        tracing::error!(retention_days, "artifact retention period is out of range");
        return;
    };
    let Some(cutoff) = chrono::Utc::now().checked_sub_signed(retention) else {
        tracing::error!(retention_days, "artifact retention cutoff is out of range");
        return;
    };
    match factory.expire_terminal_artifacts(cutoff).await {
        Ok(expired) => {
            remove_expired_worker_artifact_files(artifacts_dir, &expired).await;
        }
        Err(error) => tracing::error!(error = %error, "failed to expire worker artifacts"),
    }
}

async fn remove_expired_worker_artifact_files(
    artifacts_dir: &Path,
    artifacts: &[workbench_core::AttemptArtifactMetadata],
) {
    for artifact in artifacts {
        let path = artifacts_dir
            .join(artifact.attempt_id.to_string())
            .join(format!("{}.tar.gz", artifact.digest));
        if let Err(error) = tokio::fs::remove_file(path).await {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(error = %error, attempt = %artifact.attempt_id, "failed to remove expired worker artifact");
            }
        }
    }
}

fn store_budget_limits(config: &Config) -> workbench_core::ModelBudgetLimits {
    if config.sandboxed_agent() {
        config.model_budgets()
    } else {
        workbench_core::ModelBudgetLimits::default()
    }
}

#[cfg(test)]
mod wiring_tests {
    use super::*;

    #[tokio::test]
    async fn artifact_cleanup_removes_files_selected_by_terminal_retention() {
        let dir = tempfile::tempdir().unwrap();
        let artifact = workbench_core::AttemptArtifactMetadata {
            attempt_id: uuid::Uuid::new_v4(),
            kind: "build".into(),
            digest: "a".repeat(64),
            byte_size: 10,
            created_at: chrono::Utc::now(),
        };
        let artifact_dir = dir.path().join(artifact.attempt_id.to_string());
        tokio::fs::create_dir_all(&artifact_dir).await.unwrap();
        let archive = artifact_dir.join(format!("{}.tar.gz", artifact.digest));
        tokio::fs::write(&archive, b"archive").await.unwrap();

        remove_expired_worker_artifact_files(dir.path(), &[artifact]).await;

        assert!(!archive.exists());
    }

    #[test]
    fn gateway_in_template_mode_does_not_enable_sandbox_budget_reservations() {
        let values = [
            (workbench_core::DATABASE_URL_ENV, "postgres://example/db"),
            (workbench_core::MODEL_GATEWAY_ENABLED_ENV, "true"),
            (workbench_core::MODEL_MAX_TOKENS_PER_ATTEMPT_ENV, "100"),
            (
                workbench_core::MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV,
                "1000",
            ),
            (workbench_core::MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV, "2000"),
            (workbench_core::MODEL_GATEWAY_PROVIDER_ENV, "provider"),
            (workbench_core::MODEL_GATEWAY_MODEL_ENV, "model"),
            (
                workbench_core::MODEL_GATEWAY_BASE_URL_ENV,
                "https://models.example/v1",
            ),
            (workbench_core::MODEL_GATEWAY_API_KEY_ENV, "upstream-key"),
            (
                workbench_core::MODEL_GATEWAY_SIGNING_SECRET_ENV,
                "01234567890123456789012345678901",
            ),
        ];
        let config = Config::from_lookup(|key| {
            values
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_owned())
        })
        .unwrap();
        assert!(config.model_gateway().is_some());
        assert!(!config.sandboxed_agent());
        assert_eq!(config.model_budgets().max_attempt_tokens(), Some(100));
        assert_eq!(store_budget_limits(&config).max_attempt_tokens(), None);
    }
}
