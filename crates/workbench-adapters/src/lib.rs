mod artifact_store;
mod checks;
mod crypto;
mod docker_deployer;
mod docker_sandbox;
mod forge;
mod forgejo;
mod forgejo_registry;
mod git;
mod local;
mod local_repository;
mod managed_postgres;
mod model_gateway;
mod oidc;
mod openai;
mod opencode_agent;
mod passthrough;
mod pull_requests;
mod reconciliation;
mod spec_writer;
mod template;
mod webhook;
mod worker;
mod worker_artifact;
mod workspace;

mod caddy_ingress;
pub use caddy_ingress::{
    CaddyIngress, APPS_BASE_DOMAIN_ENV, APPS_PROXY_ADDRESS_ENV, CADDY_ROUTES_PATH_ENV,
};

#[cfg(test)]
mod docker_deployer_probe_retry_tests;

pub use artifact_store::FilesystemArtifactStore;
pub use checks::{CargoChecker, DEFAULT_CHECK_TIMEOUT};
pub use crypto::install_provider as install_crypto_provider;
pub use docker_deployer::{DockerDeployer, DockerEngine, DockerHttpClient, DockerRegistryAuth};
pub use docker_sandbox::{DockerSandbox, DockerSandboxConfig};
pub use forge::{ForgejoClient, GithubClient};
pub use forgejo::ForgejoRepository;
pub use forgejo_registry::{ForgejoRegistry, ForgejoRegistryConfig};
pub use git::{write_askpass_script, GitRunner, ASKPASS_SCRIPT, REMOVED_GIT_ENV};
pub use local::{LocalDeployer, StaticBuilder};
pub use local_repository::LocalRepository;
pub use managed_postgres::{ManagedPostgresProvisioner, PostgresAdminClient, PostgresAdminConfig};
pub use model_gateway::OpenAiCompatibleGateway;
pub use oidc::OidcProvider;
pub use openai::OpenAiChatModel;
pub use opencode_agent::OpencodeAgent;
pub use passthrough::PassthroughCustomerTranslator;
pub use pull_requests::ForgejoPullRequests;
pub use reconciliation::DeterministicReconciler;
pub use spec_writer::{ModelSpecWriter, TemplateSpecWriter};
pub use template::TemplateAgent;
pub use webhook::{ForgejoWebhook, GithubWebhook};
pub use worker::{WorkerApiClient, WorkerApiError, WorkerLoop, WorkerLoopConfig, WorkerProcessor};
pub use worker_artifact::{
    create_source_snapshot, restore_build_artifact, validate_artifact_archive, WorkerArtifactError,
};
pub use workspace::GitWorkspace;
