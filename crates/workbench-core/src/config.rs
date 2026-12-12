use crate::{Error, Result};
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_DATA_DIR: &str = ".workbench";
pub const DEFAULT_REPO_PREFIX: &str = "workbench-";
pub const DATA_DIR_ENV: &str = "WORKBENCH_DATA_DIR";
pub const DATABASE_URL_ENV: &str = "WORKBENCH_DATABASE_URL";
pub const ARTIFACT_MAX_BYTES_ENV: &str = "WORKBENCH_ARTIFACT_MAX_BYTES";
pub const ARTIFACT_RETENTION_DAYS_ENV: &str = "WORKBENCH_ARTIFACT_RETENTION_DAYS";
pub const DEFAULT_ARTIFACT_MAX_BYTES: usize = 512 * 1024 * 1024;
pub const DEFAULT_ARTIFACT_RETENTION_DAYS: i64 = 30;
pub const CUSTOMER_LINK_SECRET_ENV: &str = "WORKBENCH_CUSTOMER_LINK_SECRET";
pub const SECRET_ENCRYPTION_KEY_ENV: &str = "WORKBENCH_SECRET_ENCRYPTION_KEY";
pub const MANAGED_SERVICES_POSTGRES_ADMIN_URL_ENV: &str =
    "WORKBENCH_MANAGED_SERVICES_POSTGRES_ADMIN_URL";
pub const CONCURRENCY_ENV: &str = "WORKBENCH_CONCURRENCY";
pub const DEFAULT_CONCURRENCY: usize = 4;
pub const FORGEJO_HOST_ENV: &str = "WORKBENCH_FORGEJO_HOST";
pub const FORGEJO_PUBLIC_HOST_ENV: &str = "WORKBENCH_FORGEJO_PUBLIC_HOST";
pub const FORGEJO_OWNER_ENV: &str = "WORKBENCH_FORGEJO_OWNER";
pub const FORGEJO_PREFIX_ENV: &str = "WORKBENCH_FORGEJO_REPO_PREFIX";
pub const FORGEJO_TOKEN_ENV: &str = "WORKBENCH_FORGEJO_TOKEN";
pub const MODEL_BASE_URL_ENV: &str = "WORKBENCH_MODEL_BASE_URL";
pub const MODEL_NAME_ENV: &str = "WORKBENCH_MODEL";
pub const MODEL_API_KEY_ENV: &str = "WORKBENCH_MODEL_API_KEY";
pub const MODEL_TIMEOUT_ENV: &str = "WORKBENCH_MODEL_TIMEOUT";
pub const DEFAULT_MODEL_TIMEOUT_SECS: u64 = 60;
pub const AUTH_MODE_ENV: &str = "WORKBENCH_AUTH";
pub const AUTH_ISSUER_ENV: &str = "WORKBENCH_AUTH_ISSUER";
pub const AUTH_CLIENT_ID_ENV: &str = "WORKBENCH_AUTH_CLIENT_ID";
pub const AUTH_CLIENT_SECRET_ENV: &str = "WORKBENCH_AUTH_CLIENT_SECRET";
pub const AUTH_REDIRECT_URL_ENV: &str = "WORKBENCH_AUTH_REDIRECT_URL";
pub const AUTH_POST_LOGOUT_REDIRECT_URL_ENV: &str = "WORKBENCH_AUTH_POST_LOGOUT_REDIRECT_URL";
pub const AUTH_SCOPES_ENV: &str = "WORKBENCH_AUTH_SCOPES";
pub const AUTH_SESSION_TTL_ENV: &str = "WORKBENCH_AUTH_SESSION_TTL";
pub const AUTH_COOKIE_SECURE_ENV: &str = "WORKBENCH_AUTH_COOKIE_SECURE";
pub const OPERATOR_GROUP_ENV: &str = "WORKBENCH_OPERATOR_GROUP";
pub const DEFAULT_AUTH_SCOPES: &str = "openid profile email groups";
pub const DEFAULT_AUTH_SESSION_TTL_SECS: u64 = 8 * 60 * 60;
pub const FORGEJO_WEBHOOK_SECRET_ENV: &str = "WORKBENCH_FORGEJO_WEBHOOK_SECRET";
pub const GITHUB_WEBHOOK_SECRET_ENV: &str = "WORKBENCH_GITHUB_WEBHOOK_SECRET";
pub const GITHUB_OWNER_ENV: &str = "WORKBENCH_GITHUB_OWNER";
pub const GITHUB_TOKEN_ENV: &str = "WORKBENCH_GITHUB_TOKEN";
pub const GITHUB_API_URL_ENV: &str = "WORKBENCH_GITHUB_API_URL";
pub const GITHUB_CLONE_URL_ENV: &str = "WORKBENCH_GITHUB_CLONE_URL";
pub const DEFAULT_GITHUB_API_URL: &str = "https://api.github.com";
pub const DEFAULT_GITHUB_CLONE_URL: &str = "https://github.com";
/// Optional `owner/repo` or URL of the repository workbench is built from.
/// When set, attaching that repository to a project is refused.
pub const FACTORY_REPOSITORY_ENV: &str = "WORKBENCH_FACTORY_REPOSITORY";
pub const RUN_TIMEOUT_ENV: &str = "WORKBENCH_RUN_TIMEOUT";
pub const DEFAULT_RUN_TIMEOUT_SECS: u64 = 600;
pub const MAX_PERSONAS_PER_ORG_ENV: &str = "WORKBENCH_MAX_PERSONAS_PER_ORG";
pub const MAX_STORIES_PER_PROJECT_ENV: &str = "WORKBENCH_MAX_STORIES_PER_PROJECT";
pub const MAX_JOBS_PER_PROJECT_ENV: &str = "WORKBENCH_MAX_JOBS_PER_PROJECT";
pub const MODEL_MAX_TOKENS_PER_ATTEMPT_ENV: &str = "WORKBENCH_MODEL_MAX_TOKENS_PER_ATTEMPT";
pub const MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV: &str =
    "WORKBENCH_MODEL_MAX_TOKENS_PER_PROJECT_MONTH";
pub const MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV: &str = "WORKBENCH_MODEL_MAX_TOKENS_PER_ORG_MONTH";
pub const MODEL_GATEWAY_ENABLED_ENV: &str = "WORKBENCH_MODEL_GATEWAY_ENABLED";
pub const MODEL_GATEWAY_PROVIDER_ENV: &str = "WORKBENCH_MODEL_GATEWAY_PROVIDER";
pub const MODEL_GATEWAY_MODEL_ENV: &str = "WORKBENCH_MODEL_GATEWAY_MODEL";
pub const MODEL_GATEWAY_BASE_URL_ENV: &str = "WORKBENCH_MODEL_GATEWAY_BASE_URL";
pub const MODEL_GATEWAY_API_KEY_ENV: &str = "WORKBENCH_MODEL_GATEWAY_API_KEY";
pub const MODEL_GATEWAY_SIGNING_SECRET_ENV: &str = "WORKBENCH_MODEL_GATEWAY_SIGNING_SECRET";
pub const MODEL_GATEWAY_TIMEOUT_SECS_ENV: &str = "WORKBENCH_MODEL_GATEWAY_TIMEOUT_SECS";
pub const CODING_AGENT_MODE_ENV: &str = "WORKBENCH_CODING_AGENT_MODE";
pub const MODEL_GATEWAY_AGENT_URL_ENV: &str = "WORKBENCH_MODEL_GATEWAY_AGENT_URL";
pub const DEFAULT_MODEL_GATEWAY_TIMEOUT_SECS: u64 = 300;
pub const DOCKER_API_URL_ENV: &str = "WORKBENCH_DOCKER_API_URL";
pub const SANDBOX_RUNTIME_ENV: &str = "WORKBENCH_SANDBOX_RUNTIME";
pub const SANDBOX_IMAGE_ENV: &str = "WORKBENCH_SANDBOX_IMAGE";
pub const SANDBOX_NETWORK_ENV: &str = "WORKBENCH_SANDBOX_NETWORK";
pub const SANDBOX_ALLOWED_DESTINATIONS_ENV: &str = "WORKBENCH_SANDBOX_ALLOWED_DESTINATIONS";
pub const SANDBOX_MODE_ENV: &str = "WORKBENCH_SANDBOX_MODE";
pub const DEFAULT_SANDBOX_WALL_CLOCK_SECS: u64 = 600;
pub const SANDBOX_CREDENTIAL_STARTUP_MARGIN_SECS: u64 = 60;
pub const SANDBOX_CREDENTIAL_LIFETIME_SECS: u64 =
    DEFAULT_SANDBOX_WALL_CLOCK_SECS + SANDBOX_CREDENTIAL_STARTUP_MARGIN_SECS;
pub const DEFAULT_MAX_PERSONAS_PER_ORG: usize = 50;
pub const DEFAULT_MAX_STORIES_PER_PROJECT: usize = 100;
pub const DEFAULT_MAX_JOBS_PER_PROJECT: usize = 40;

/// Forgejo settings. `owner` is the organization that owns generated
/// repositories; the token is deliberately unreadable through `Debug` so a
/// logged config cannot leak it.
///
/// `host` is the address the workbench itself uses for the API and git.
/// `public_host` is only how clients are shown repositories; it never carries
/// traffic.
#[derive(Clone)]
pub struct ForgejoConfig {
    host: String,
    public_host: Option<String>,
    owner: String,
    repo_prefix: String,
    token: String,
}

impl ForgejoConfig {
    pub fn new(
        host: impl Into<String>,
        owner: impl Into<String>,
        repo_prefix: impl Into<String>,
        token: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into().trim_end_matches('/').to_string(),
            public_host: None,
            owner: owner.into(),
            repo_prefix: repo_prefix.into(),
            token: token.into(),
        }
    }

    /// Sets the base URL clients are shown for repositories.
    pub fn with_public_host(mut self, public_host: impl Into<String>) -> Self {
        self.public_host = Some(public_host.into().trim_end_matches('/').to_string());
        self
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    /// Base URL for user-visible repository references, if configured.
    pub fn public_host(&self) -> Option<&str> {
        self.public_host.as_deref()
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn repo_prefix(&self) -> &str {
        &self.repo_prefix
    }

    pub fn token(&self) -> &str {
        &self.token
    }
}

impl fmt::Debug for ForgejoConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForgejoConfig")
            .field("host", &self.host)
            .field("public_host", &self.public_host)
            .field("owner", &self.owner)
            .field("repo_prefix", &self.repo_prefix)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// Forgejo half of the webhook configuration. The repository host and token
/// come from [`ForgejoConfig`]; only the owner scope and signing secret belong
/// to ingress.
#[derive(Clone)]
pub struct ForgejoWebhookConfig {
    owner: String,
    secret: String,
}

impl ForgejoWebhookConfig {
    pub fn new(owner: impl Into<String>, secret: impl Into<String>) -> Self {
        Self {
            owner: owner.into(),
            secret: secret.into(),
        }
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn secret(&self) -> &str {
        &self.secret
    }
}

impl fmt::Debug for ForgejoWebhookConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForgejoWebhookConfig")
            .field("owner", &self.owner)
            .field("secret", &"<redacted>")
            .finish()
    }
}

/// GitHub settings used by webhook ingress and event agents.
#[derive(Clone)]
pub struct GithubConfig {
    owner: String,
    token: String,
    webhook_secret: String,
    api_url: String,
    clone_url: String,
}

impl GithubConfig {
    pub fn new(
        owner: impl Into<String>,
        token: impl Into<String>,
        webhook_secret: impl Into<String>,
        api_url: impl Into<String>,
        clone_url: impl Into<String>,
    ) -> Self {
        Self {
            owner: owner.into(),
            token: token.into(),
            webhook_secret: webhook_secret.into(),
            api_url: api_url.into().trim_end_matches('/').to_string(),
            clone_url: clone_url.into().trim_end_matches('/').to_string(),
        }
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn webhook_secret(&self) -> &str {
        &self.webhook_secret
    }

    pub fn api_url(&self) -> &str {
        &self.api_url
    }

    pub fn clone_url(&self) -> &str {
        &self.clone_url
    }
}

impl fmt::Debug for GithubConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GithubConfig")
            .field("owner", &self.owner)
            .field("token", &"<redacted>")
            .field("webhook_secret", &"<redacted>")
            .field("api_url", &self.api_url)
            .field("clone_url", &self.clone_url)
            .finish()
    }
}

/// Configured providers. `None` means the provider's webhook route is not
/// mounted, so an unconfigured instance exposes no ingress.
#[derive(Clone, Debug, Default)]
pub struct WebhooksConfig {
    forgejo: Option<ForgejoWebhookConfig>,
    github: Option<GithubConfig>,
}

impl WebhooksConfig {
    pub fn new(forgejo: Option<ForgejoWebhookConfig>, github: Option<GithubConfig>) -> Self {
        Self { forgejo, github }
    }

    pub fn forgejo(&self) -> Option<&ForgejoWebhookConfig> {
        self.forgejo.as_ref()
    }

    pub fn github(&self) -> Option<&GithubConfig> {
        self.github.as_ref()
    }
}

/// OpenAI-compatible chat model settings. The key is deliberately unreadable
/// through `Debug` so a logged config cannot leak it.
#[derive(Clone)]
pub struct ModelConfig {
    base_url: String,
    model: String,
    api_key: String,
    timeout: Duration,
}

impl ModelConfig {
    pub fn new(
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: impl Into<String>,
        timeout: Duration,
    ) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            model: model.into(),
            api_key: api_key.into(),
            timeout,
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn api_key(&self) -> &str {
        &self.api_key
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }
}

impl fmt::Debug for ModelConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelConfig")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &"<redacted>")
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// One OIDC client registration. `issuer` is the per-client issuer URL, not
/// the discovery document; the adapter appends the well-known path.
#[derive(Clone)]
pub struct OidcConfig {
    issuer: String,
    client_id: String,
    client_secret: String,
    redirect_url: String,
    post_logout_redirect_url: Option<String>,
    scopes: Vec<String>,
}

impl OidcConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        issuer: impl Into<String>,
        client_id: impl Into<String>,
        client_secret: impl Into<String>,
        redirect_url: impl Into<String>,
        post_logout_redirect_url: Option<String>,
        scopes: Vec<String>,
    ) -> Self {
        Self {
            issuer: issuer.into().trim_end_matches('/').to_string(),
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            redirect_url: redirect_url.into(),
            post_logout_redirect_url,
            scopes,
        }
    }

    pub fn issuer(&self) -> &str {
        &self.issuer
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }

    pub fn client_secret(&self) -> &str {
        &self.client_secret
    }

    pub fn redirect_url(&self) -> &str {
        &self.redirect_url
    }

    pub fn post_logout_redirect_url(&self) -> Option<&str> {
        self.post_logout_redirect_url.as_deref()
    }

    pub fn scopes(&self) -> &[String] {
        &self.scopes
    }
}

impl fmt::Debug for OidcConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OidcConfig")
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("redirect_url", &self.redirect_url)
            .field("post_logout_redirect_url", &self.post_logout_redirect_url)
            .field("scopes", &self.scopes)
            .finish()
    }
}

/// Authentication settings. Present only when auth is enabled.
#[derive(Clone, Debug)]
pub struct AuthConfig {
    oidc: OidcConfig,
    session_ttl: Duration,
    cookie_secure: bool,
}

impl AuthConfig {
    pub fn new(oidc: OidcConfig, session_ttl: Duration, cookie_secure: bool) -> Self {
        Self {
            oidc,
            session_ttl,
            cookie_secure,
        }
    }

    pub fn oidc(&self) -> &OidcConfig {
        &self.oidc
    }

    pub fn session_ttl(&self) -> Duration {
        self.session_ttl
    }

    pub fn cookie_secure(&self) -> bool {
        self.cookie_secure
    }
}

/// Runtime configuration read once at startup.
#[derive(Clone, Debug)]
pub struct Config {
    data_dir: PathBuf,
    database_url: String,
    concurrency: usize,
    forgejo: Option<ForgejoConfig>,
    model: Option<ModelConfig>,
    auth: Option<AuthConfig>,
    operator_group: Option<String>,
    webhooks: Option<WebhooksConfig>,
    factory_repository: Option<String>,
    run_timeout: Duration,
    discovery_limits: DiscoveryLimits,
    model_budgets: ModelBudgetLimits,
    model_gateway: Option<ModelGatewayConfig>,
    model_gateway_timeout: Duration,
    sandboxed_agent: bool,
    model_gateway_agent_url: Option<String>,
    customer_link_secret: Option<SecretValue>,
    artifact_max_bytes: usize,
    artifact_retention_days: i64,
    managed_postgres_admin_url: Option<SecretValue>,
    secret_encryption_key: Option<SecretValue>,
}

#[derive(Clone)]
struct SecretValue(String);

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

#[derive(Clone)]
pub struct ModelGatewayConfig {
    provider: String,
    model: String,
    base_url: String,
    api_key: String,
    signing_secret: String,
}

impl ModelGatewayConfig {
    pub fn new(
        provider: impl Into<String>,
        model: impl Into<String>,
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        signing_secret: impl Into<String>,
    ) -> Result<Self> {
        let provider = provider.into();
        let model = model.into();
        if provider.trim().is_empty() {
            return Err(Error::Config(format!(
                "{MODEL_GATEWAY_PROVIDER_ENV} must be set"
            )));
        }
        if model.trim().is_empty() {
            return Err(Error::Config(format!(
                "{MODEL_GATEWAY_MODEL_ENV} must be set"
            )));
        }
        let base_url = http_url(&base_url.into(), MODEL_GATEWAY_BASE_URL_ENV)?;
        let api_key = api_key.into();
        if api_key.trim().is_empty() {
            return Err(Error::Config(format!(
                "{MODEL_GATEWAY_API_KEY_ENV} must be set"
            )));
        }
        let signing_secret = signing_secret.into();
        if signing_secret.len() < 32 {
            return Err(Error::Config(format!(
                "{MODEL_GATEWAY_SIGNING_SECRET_ENV} must contain at least 32 bytes"
            )));
        }
        Ok(Self {
            provider,
            model,
            base_url,
            api_key,
            signing_secret,
        })
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }
    pub fn model(&self) -> &str {
        &self.model
    }
    pub fn base_url(&self) -> &str {
        &self.base_url
    }
    pub fn api_key(&self) -> &str {
        &self.api_key
    }
    pub fn signing_secret(&self) -> &str {
        &self.signing_secret
    }
}

impl fmt::Debug for ModelGatewayConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelGatewayConfig")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("base_url", &self.base_url)
            .field("api_key", &"<redacted>")
            .field("signing_secret", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiscoveryLimits {
    max_personas_per_org: usize,
    max_stories_per_project: usize,
    max_jobs_per_project: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModelBudgetLimits {
    max_attempt_tokens: Option<i64>,
    max_project_month_tokens: Option<i64>,
    max_org_month_tokens: Option<i64>,
}

impl ModelBudgetLimits {
    pub fn new(
        max_attempt_tokens: Option<i64>,
        max_project_month_tokens: Option<i64>,
        max_org_month_tokens: Option<i64>,
    ) -> Result<Self> {
        for (variable, value) in [
            (MODEL_MAX_TOKENS_PER_ATTEMPT_ENV, max_attempt_tokens),
            (
                MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV,
                max_project_month_tokens,
            ),
            (MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV, max_org_month_tokens),
        ] {
            if value.is_some_and(|tokens| tokens <= 0) {
                return Err(Error::Config(format!(
                    "{variable} must be greater than zero"
                )));
            }
        }
        if (max_project_month_tokens.is_some() || max_org_month_tokens.is_some())
            && max_attempt_tokens.is_none()
        {
            return Err(Error::Config(format!(
                "{MODEL_MAX_TOKENS_PER_ATTEMPT_ENV} must be set when a monthly model budget is set"
            )));
        }
        Ok(Self {
            max_attempt_tokens,
            max_project_month_tokens,
            max_org_month_tokens,
        })
    }

    pub fn max_attempt_tokens(self) -> Option<i64> {
        self.max_attempt_tokens
    }

    pub fn max_project_month_tokens(self) -> Option<i64> {
        self.max_project_month_tokens
    }

    pub fn max_org_month_tokens(self) -> Option<i64> {
        self.max_org_month_tokens
    }
}

fn optional_positive_i64(
    non_empty: &impl Fn(&str) -> Option<String>,
    variable: &str,
) -> Result<Option<i64>> {
    non_empty(variable)
        .map(|value| {
            let tokens = value.parse::<i64>().map_err(|_| {
                Error::Config(format!("{variable} must be a whole number of tokens"))
            })?;
            if tokens <= 0 {
                return Err(Error::Config(format!(
                    "{variable} must be greater than zero"
                )));
            }
            Ok(tokens)
        })
        .transpose()
}

fn positive_i64(
    non_empty: &impl Fn(&str) -> Option<String>,
    variable: &str,
    default: i64,
) -> Result<i64> {
    let Some(value) = non_empty(variable) else {
        return Ok(default);
    };
    let parsed = value
        .parse::<i64>()
        .map_err(|_| Error::Config(format!("{variable} must be a whole number")))?;
    if parsed <= 0 {
        return Err(Error::Config(format!(
            "{variable} must be greater than zero"
        )));
    }
    Ok(parsed)
}

impl DiscoveryLimits {
    pub fn new(
        max_personas_per_org: usize,
        max_stories_per_project: usize,
        max_jobs_per_project: usize,
    ) -> Self {
        Self {
            max_personas_per_org,
            max_stories_per_project,
            max_jobs_per_project,
        }
    }

    pub fn max_personas_per_org(self) -> usize {
        self.max_personas_per_org
    }

    pub fn max_stories_per_project(self) -> usize {
        self.max_stories_per_project
    }

    pub fn max_jobs_per_project(self) -> usize {
        self.max_jobs_per_project
    }
}

impl Default for DiscoveryLimits {
    fn default() -> Self {
        Self::new(
            DEFAULT_MAX_PERSONAS_PER_ORG,
            DEFAULT_MAX_STORIES_PER_PROJECT,
            DEFAULT_MAX_JOBS_PER_PROJECT,
        )
    }
}

/// Reduces a repository reference to its canonical `owner/repo` form, the one
/// the forge resolves a git-http request to, so a configured value and any
/// candidate URL compare equal exactly when they name the same repository.
///
/// The scheme, host, credentials, query and fragment are dropped. The path is
/// percent-decoded once (the forge decodes once, so `%252E` stays the literal
/// `%2E`; invalid escapes stay literal; `%2F` becomes a separator, which is
/// conservative), lowercased, stripped of a trailing `.git` in any case, and
/// has repeated, leading and trailing `/` and trailing `.` removed.
pub fn normalize_repository_ref(value: &str) -> String {
    let value = value.trim();
    let path = match value.split_once("://") {
        Some((_, rest)) => rest.split_once('/').map_or("", |(_, path)| path),
        None => value,
    };
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let path = percent_decode_once(path).to_lowercase();
    let path = path.split('/').filter(|part| !part.is_empty());
    let path = path.collect::<Vec<_>>().join("/");
    let path = path.trim_end_matches('.');
    let path = path.strip_suffix(".git").unwrap_or(path);
    path.trim_end_matches(['/', '.']).to_string()
}

fn percent_decode_once(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = (bytes[index] == b'%')
            .then(|| bytes.get(index + 1..index + 3))
            .flatten()
            .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(byte) => {
                decoded.push(byte);
                index += 3;
            }
            None => {
                decoded.push(bytes[index]);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Reads the optional factory repository. A value that does not reduce to
/// `owner/repo` is a startup error: a guard that can never match is worse than
/// none.
fn factory_repository(non_empty: &impl Fn(&str) -> Option<String>) -> Result<Option<String>> {
    let Some(value) = non_empty(FACTORY_REPOSITORY_ENV) else {
        return Ok(None);
    };
    let normalized = normalize_repository_ref(&value);
    let mut segments = normalized.split('/');
    match (segments.next(), segments.next(), segments.next()) {
        (Some(owner), Some(repo), None) if !owner.is_empty() && !repo.is_empty() => {
            Ok(Some(normalized))
        }
        _ => Err(Error::Config(format!(
            "{FACTORY_REPOSITORY_ENV} must be `owner/repo` or a repository URL"
        ))),
    }
}

/// Reads the model settings. All three required variables must be present or
/// absent together; a partial set is a startup error rather than a silently
/// disabled chat.
fn model_config(lookup: &impl Fn(&str) -> Option<String>) -> Result<Option<ModelConfig>> {
    match (
        lookup(MODEL_BASE_URL_ENV),
        lookup(MODEL_NAME_ENV),
        lookup(MODEL_API_KEY_ENV),
    ) {
        (None, None, None) => Ok(None),
        (Some(base_url), Some(model), Some(api_key)) => {
            let timeout = match lookup(MODEL_TIMEOUT_ENV) {
                None => Duration::from_secs(DEFAULT_MODEL_TIMEOUT_SECS),
                Some(value) => {
                    let secs = value.parse::<u64>().map_err(|_| {
                        Error::Config(format!(
                            "{MODEL_TIMEOUT_ENV} must be a whole number of seconds"
                        ))
                    })?;
                    if secs == 0 {
                        return Err(Error::Config(format!(
                            "{MODEL_TIMEOUT_ENV} must be greater than zero"
                        )));
                    }
                    Duration::from_secs(secs)
                }
            };
            Ok(Some(ModelConfig::new(base_url, model, api_key, timeout)))
        }
        _ => Err(Error::Config(format!(
            "{MODEL_BASE_URL_ENV}, {MODEL_NAME_ENV}, and {MODEL_API_KEY_ENV} must be set together"
        ))),
    }
}

const OIDC_REQUIRED: [&str; 4] = [
    AUTH_ISSUER_ENV,
    AUTH_CLIENT_ID_ENV,
    AUTH_CLIENT_SECRET_ENV,
    AUTH_REDIRECT_URL_ENV,
];

/// Reads the auth settings. Disabled mode rejects stray auth variables so a
/// half-configured deployment cannot silently stay open.
fn auth_config(non_empty: &impl Fn(&str) -> Option<String>) -> Result<Option<AuthConfig>> {
    let mode = non_empty(AUTH_MODE_ENV).unwrap_or_else(|| "disabled".to_string());
    let stray = OIDC_REQUIRED
        .iter()
        .chain([
            &AUTH_POST_LOGOUT_REDIRECT_URL_ENV,
            &AUTH_SCOPES_ENV,
            &AUTH_SESSION_TTL_ENV,
            &AUTH_COOKIE_SECURE_ENV,
        ])
        .any(|key| non_empty(key).is_some());

    match mode.as_str() {
        "disabled" => {
            if stray {
                return Err(Error::Config(format!(
                    "{AUTH_MODE_ENV}=oidc must be set when any other auth variable is configured"
                )));
            }
            Ok(None)
        }
        "oidc" => {
            let issuer = required(non_empty, AUTH_ISSUER_ENV)?;
            let client_id = required(non_empty, AUTH_CLIENT_ID_ENV)?;
            let client_secret = required(non_empty, AUTH_CLIENT_SECRET_ENV)?;
            let redirect_url = required(non_empty, AUTH_REDIRECT_URL_ENV)?;
            let post_logout_redirect_url = non_empty(AUTH_POST_LOGOUT_REDIRECT_URL_ENV);
            let scopes = non_empty(AUTH_SCOPES_ENV)
                .unwrap_or_else(|| DEFAULT_AUTH_SCOPES.to_string())
                .split(|ch: char| ch.is_whitespace() || ch == ',')
                .filter(|scope| !scope.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>();
            if scopes.is_empty() {
                return Err(Error::Config(format!(
                    "{AUTH_SCOPES_ENV} must list at least one scope"
                )));
            }
            let session_ttl = match non_empty(AUTH_SESSION_TTL_ENV) {
                None => Duration::from_secs(DEFAULT_AUTH_SESSION_TTL_SECS),
                Some(value) => {
                    let secs = value.parse::<u64>().map_err(|_| {
                        Error::Config(format!(
                            "{AUTH_SESSION_TTL_ENV} must be a whole number of seconds"
                        ))
                    })?;
                    if secs == 0 {
                        return Err(Error::Config(format!(
                            "{AUTH_SESSION_TTL_ENV} must be greater than zero"
                        )));
                    }
                    Duration::from_secs(secs)
                }
            };
            let cookie_secure = match non_empty(AUTH_COOKIE_SECURE_ENV).as_deref() {
                None | Some("true") => true,
                Some("false") => false,
                Some(_) => {
                    return Err(Error::Config(format!(
                        "{AUTH_COOKIE_SECURE_ENV} must be `true` or `false`"
                    )))
                }
            };
            Ok(Some(AuthConfig::new(
                OidcConfig::new(
                    issuer,
                    client_id,
                    client_secret,
                    redirect_url,
                    post_logout_redirect_url,
                    scopes,
                ),
                session_ttl,
                cookie_secure,
            )))
        }
        other => Err(Error::Config(format!(
            "{AUTH_MODE_ENV} must be `disabled` or `oidc`, got `{other}`"
        ))),
    }
}

fn required(non_empty: &impl Fn(&str) -> Option<String>, key: &str) -> Result<String> {
    non_empty(key)
        .ok_or_else(|| Error::Config(format!("{key} must be set when {AUTH_MODE_ENV}=oidc")))
}

fn webhook_required(
    non_empty: &impl Fn(&str) -> Option<String>,
    key: &str,
    trigger: &str,
) -> Result<String> {
    non_empty(key).ok_or_else(|| Error::Config(format!("{key} must be set when {trigger} is set")))
}

fn http_url(value: &str, key: &str) -> Result<String> {
    let value = value.trim_end_matches('/');
    if value.len() <= "https://".len()
        || !(value.starts_with("http://") || value.starts_with("https://"))
    {
        return Err(Error::Config(format!(
            "{key} must be an absolute http(s) URL"
        )));
    }
    Ok(value.to_string())
}

fn positive_seconds(
    non_empty: &impl Fn(&str) -> Option<String>,
    key: &str,
    default: u64,
) -> Result<Duration> {
    let Some(value) = non_empty(key) else {
        return Ok(Duration::from_secs(default));
    };
    let seconds = value
        .parse::<u64>()
        .map_err(|_| Error::Config(format!("{key} must be a whole number of seconds")))?;
    if seconds == 0 {
        return Err(Error::Config(format!("{key} must be greater than zero")));
    }
    Ok(Duration::from_secs(seconds))
}

/// Webhook ingress is opt-in per provider. A provider is enabled only when its
/// secret is present; a partial set of its variables fails startup.
fn webhooks_config(non_empty: &impl Fn(&str) -> Option<String>) -> Result<Option<WebhooksConfig>> {
    let forgejo_secret = non_empty(FORGEJO_WEBHOOK_SECRET_ENV);
    let github_secret = non_empty(GITHUB_WEBHOOK_SECRET_ENV);
    let github_variables = [
        GITHUB_OWNER_ENV,
        GITHUB_TOKEN_ENV,
        GITHUB_API_URL_ENV,
        GITHUB_CLONE_URL_ENV,
    ]
    .iter()
    .any(|key| non_empty(key).is_some());
    if github_secret.is_none() && github_variables {
        return Err(Error::Config(format!(
            "{GITHUB_WEBHOOK_SECRET_ENV} must be set when any other GitHub webhook variable is configured"
        )));
    }

    let forgejo = match forgejo_secret {
        None => None,
        Some(secret) => {
            webhook_required(non_empty, FORGEJO_HOST_ENV, FORGEJO_WEBHOOK_SECRET_ENV)?;
            let owner = webhook_required(non_empty, FORGEJO_OWNER_ENV, FORGEJO_WEBHOOK_SECRET_ENV)?;
            webhook_required(non_empty, FORGEJO_TOKEN_ENV, FORGEJO_WEBHOOK_SECRET_ENV)?;
            Some(ForgejoWebhookConfig::new(owner, secret))
        }
    };

    let github = match github_secret {
        None => None,
        Some(secret) => {
            let owner = webhook_required(non_empty, GITHUB_OWNER_ENV, GITHUB_WEBHOOK_SECRET_ENV)?;
            let token = webhook_required(non_empty, GITHUB_TOKEN_ENV, GITHUB_WEBHOOK_SECRET_ENV)?;
            let api_url = match non_empty(GITHUB_API_URL_ENV) {
                Some(value) => http_url(&value, GITHUB_API_URL_ENV)?,
                None => DEFAULT_GITHUB_API_URL.to_string(),
            };
            let clone_url = match non_empty(GITHUB_CLONE_URL_ENV) {
                Some(value) => http_url(&value, GITHUB_CLONE_URL_ENV)?,
                None => DEFAULT_GITHUB_CLONE_URL.to_string(),
            };
            Some(GithubConfig::new(owner, token, secret, api_url, clone_url))
        }
    };

    if forgejo.is_none() && github.is_none() {
        Ok(None)
    } else {
        Ok(Some(WebhooksConfig::new(forgejo, github)))
    }
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Builds a config from a lookup function so tests do not mutate the
    /// process environment.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let non_empty = |key: &str| {
            lookup(key)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };

        let data_dir = non_empty(DATA_DIR_ENV).unwrap_or_else(|| DEFAULT_DATA_DIR.to_string());
        let customer_link_secret = non_empty(CUSTOMER_LINK_SECRET_ENV);
        let managed_postgres_admin_url = non_empty(MANAGED_SERVICES_POSTGRES_ADMIN_URL_ENV);
        let secret_encryption_key = non_empty(SECRET_ENCRYPTION_KEY_ENV);
        crate::SecretEncryptionKey::from_lookup(
            managed_postgres_admin_url.is_some(),
            secret_encryption_key.as_deref(),
        )?;
        if customer_link_secret
            .as_ref()
            .is_some_and(|secret| secret.len() < 32)
        {
            return Err(Error::Config(format!(
                "{CUSTOMER_LINK_SECRET_ENV} must contain at least 32 bytes"
            )));
        }
        let customer_link_secret = customer_link_secret.map(SecretValue);
        let repo_prefix =
            non_empty(FORGEJO_PREFIX_ENV).unwrap_or_else(|| DEFAULT_REPO_PREFIX.to_string());
        let model = model_config(&non_empty)?;
        let auth = auth_config(&non_empty)?;
        let operator_group = match lookup(OPERATOR_GROUP_ENV) {
            None => None,
            Some(value) if value.trim().is_empty() => {
                return Err(Error::Config(format!(
                    "{OPERATOR_GROUP_ENV} must not be empty"
                )))
            }
            Some(value) => Some(value.trim().to_string()),
        };
        if operator_group.is_some() && auth.is_none() {
            return Err(Error::Config(format!(
                "{OPERATOR_GROUP_ENV} requires authentication to be enabled"
            )));
        }
        let concurrency = match non_empty(CONCURRENCY_ENV) {
            None => DEFAULT_CONCURRENCY,
            Some(value) => {
                let parsed = value.parse::<usize>().map_err(|_| {
                    Error::Config(format!("{CONCURRENCY_ENV} must be a whole number"))
                })?;
                if parsed == 0 {
                    return Err(Error::Config(format!(
                        "{CONCURRENCY_ENV} must be greater than zero"
                    )));
                }
                parsed
            }
        };
        let webhooks = webhooks_config(&non_empty)?;
        let factory_repository = factory_repository(&non_empty)?;
        let run_timeout = positive_seconds(&non_empty, RUN_TIMEOUT_ENV, DEFAULT_RUN_TIMEOUT_SECS)?;
        let artifact_max_bytes = positive_usize(
            &non_empty,
            ARTIFACT_MAX_BYTES_ENV,
            DEFAULT_ARTIFACT_MAX_BYTES,
        )?;
        let artifact_retention_days = positive_i64(
            &non_empty,
            ARTIFACT_RETENTION_DAYS_ENV,
            DEFAULT_ARTIFACT_RETENTION_DAYS,
        )?;
        let model_gateway_timeout = positive_seconds(
            &non_empty,
            MODEL_GATEWAY_TIMEOUT_SECS_ENV,
            DEFAULT_MODEL_GATEWAY_TIMEOUT_SECS,
        )?;
        let discovery_limits = DiscoveryLimits::new(
            positive_usize(
                &non_empty,
                MAX_PERSONAS_PER_ORG_ENV,
                DEFAULT_MAX_PERSONAS_PER_ORG,
            )?,
            positive_usize(
                &non_empty,
                MAX_STORIES_PER_PROJECT_ENV,
                DEFAULT_MAX_STORIES_PER_PROJECT,
            )?,
            positive_usize(
                &non_empty,
                MAX_JOBS_PER_PROJECT_ENV,
                DEFAULT_MAX_JOBS_PER_PROJECT,
            )?,
        );
        let model_budgets = ModelBudgetLimits::new(
            optional_positive_i64(&non_empty, MODEL_MAX_TOKENS_PER_ATTEMPT_ENV)?,
            optional_positive_i64(&non_empty, MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV)?,
            optional_positive_i64(&non_empty, MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV)?,
        )?;
        let sandboxed_agent = match non_empty(CODING_AGENT_MODE_ENV).as_deref() {
            None | Some("template") => false,
            Some("sandboxed") => true,
            Some(_) => {
                return Err(Error::Config(format!(
                    "{CODING_AGENT_MODE_ENV} must be template or sandboxed"
                )))
            }
        };
        let model_gateway_agent_url = if sandboxed_agent {
            let mut missing = [
                MODEL_GATEWAY_ENABLED_ENV,
                MODEL_GATEWAY_PROVIDER_ENV,
                MODEL_GATEWAY_MODEL_ENV,
                MODEL_GATEWAY_BASE_URL_ENV,
                MODEL_GATEWAY_API_KEY_ENV,
                MODEL_GATEWAY_SIGNING_SECRET_ENV,
                MODEL_MAX_TOKENS_PER_ATTEMPT_ENV,
                MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV,
                MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV,
                MODEL_GATEWAY_AGENT_URL_ENV,
                DOCKER_API_URL_ENV,
                SANDBOX_RUNTIME_ENV,
                SANDBOX_IMAGE_ENV,
                SANDBOX_NETWORK_ENV,
                SANDBOX_ALLOWED_DESTINATIONS_ENV,
            ]
            .into_iter()
            .filter(|key| non_empty(key).is_none())
            .collect::<Vec<_>>();
            missing.sort_unstable();
            if !missing.is_empty() {
                return Err(Error::Config(format!(
                    "{CODING_AGENT_MODE_ENV}=sandboxed requires these settings: {}",
                    missing.join(", ")
                )));
            }
            if non_empty(MODEL_GATEWAY_ENABLED_ENV).as_deref() != Some("true") {
                return Err(Error::Config(format!(
                    "{MODEL_GATEWAY_ENABLED_ENV} must be true when {CODING_AGENT_MODE_ENV}=sandboxed"
                )));
            }
            Some(http_url(
                &non_empty(MODEL_GATEWAY_AGENT_URL_ENV).expect("validated above"),
                MODEL_GATEWAY_AGENT_URL_ENV,
            )?)
        } else {
            None
        };
        let model_gateway = match non_empty(MODEL_GATEWAY_ENABLED_ENV).as_deref() {
            None | Some("false") => None,
            Some("true") => {
                let mut missing = [
                    MODEL_MAX_TOKENS_PER_ATTEMPT_ENV,
                    MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV,
                    MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV,
                    MODEL_GATEWAY_PROVIDER_ENV,
                    MODEL_GATEWAY_MODEL_ENV,
                    MODEL_GATEWAY_BASE_URL_ENV,
                    MODEL_GATEWAY_API_KEY_ENV,
                    MODEL_GATEWAY_SIGNING_SECRET_ENV,
                ]
                .into_iter()
                .filter(|key| non_empty(key).is_none())
                .collect::<Vec<_>>();
                if !missing.is_empty() {
                    missing.sort_unstable();
                    return Err(Error::Config(format!(
                        "{MODEL_GATEWAY_ENABLED_ENV} requires these settings: {}",
                        missing.join(", ")
                    )));
                }
                Some(ModelGatewayConfig::new(
                    non_empty(MODEL_GATEWAY_PROVIDER_ENV).expect("validated above"),
                    non_empty(MODEL_GATEWAY_MODEL_ENV).expect("validated above"),
                    non_empty(MODEL_GATEWAY_BASE_URL_ENV).expect("validated above"),
                    non_empty(MODEL_GATEWAY_API_KEY_ENV).expect("validated above"),
                    non_empty(MODEL_GATEWAY_SIGNING_SECRET_ENV).expect("validated above"),
                )?)
            }
            Some(_) => {
                return Err(Error::Config(format!(
                    "{MODEL_GATEWAY_ENABLED_ENV} must be true or false"
                )))
            }
        };
        let database_url = non_empty(DATABASE_URL_ENV).ok_or_else(|| {
            Error::Config(format!(
                "{DATABASE_URL_ENV} must be set, for example \
                 postgres://user:password@host:5432/workbench"
            ))
        })?;

        let Some(host) = non_empty(FORGEJO_HOST_ENV) else {
            return Ok(Self {
                data_dir: PathBuf::from(data_dir),
                database_url,
                concurrency,
                forgejo: None,
                model,
                auth,
                operator_group,
                webhooks,
                factory_repository,
                run_timeout,
                discovery_limits,
                model_budgets,
                model_gateway,
                model_gateway_timeout,
                sandboxed_agent,
                model_gateway_agent_url,
                customer_link_secret,
                artifact_max_bytes,
                artifact_retention_days,
                managed_postgres_admin_url: managed_postgres_admin_url.map(SecretValue),
                secret_encryption_key: secret_encryption_key.map(SecretValue),
            });
        };
        let public_host = non_empty(FORGEJO_PUBLIC_HOST_ENV)
            .map(|value| http_url(&value, FORGEJO_PUBLIC_HOST_ENV))
            .transpose()?;
        let owner = non_empty(FORGEJO_OWNER_ENV).ok_or_else(|| {
            Error::Config(format!(
                "{FORGEJO_OWNER_ENV} must be set when {FORGEJO_HOST_ENV} is set"
            ))
        })?;
        let token = non_empty(FORGEJO_TOKEN_ENV).ok_or_else(|| {
            Error::Config(format!(
                "{FORGEJO_TOKEN_ENV} must be set when {FORGEJO_HOST_ENV} is set"
            ))
        })?;

        let mut forgejo = ForgejoConfig::new(host, owner, repo_prefix, token);
        if let Some(public_host) = public_host {
            forgejo = forgejo.with_public_host(public_host);
        }

        Ok(Self {
            data_dir: PathBuf::from(data_dir),
            database_url,
            concurrency,
            forgejo: Some(forgejo),
            model,
            auth,
            operator_group,
            webhooks,
            factory_repository,
            run_timeout,
            discovery_limits,
            model_budgets,
            model_gateway,
            model_gateway_timeout,
            sandboxed_agent,
            model_gateway_agent_url,
            customer_link_secret,
            artifact_max_bytes,
            artifact_retention_days,
            managed_postgres_admin_url: managed_postgres_admin_url.map(SecretValue),
            secret_encryption_key: secret_encryption_key.map(SecretValue),
        })
    }

    /// Local, credential-free configuration rooted at `data_dir`, using the
    /// given database.
    pub fn local(data_dir: impl Into<PathBuf>, database_url: impl Into<String>) -> Self {
        Self {
            data_dir: data_dir.into(),
            database_url: database_url.into(),
            concurrency: DEFAULT_CONCURRENCY,
            forgejo: None,
            model: None,
            auth: None,
            operator_group: None,
            webhooks: None,
            factory_repository: None,
            run_timeout: Duration::from_secs(DEFAULT_RUN_TIMEOUT_SECS),
            discovery_limits: DiscoveryLimits::default(),
            model_budgets: ModelBudgetLimits::default(),
            model_gateway: None,
            model_gateway_timeout: Duration::from_secs(DEFAULT_MODEL_GATEWAY_TIMEOUT_SECS),
            sandboxed_agent: false,
            model_gateway_agent_url: None,
            customer_link_secret: None,
            artifact_max_bytes: DEFAULT_ARTIFACT_MAX_BYTES,
            artifact_retention_days: DEFAULT_ARTIFACT_RETENTION_DAYS,
            managed_postgres_admin_url: None,
            secret_encryption_key: None,
        }
    }

    /// Adds webhook ingress configuration. Used by tests and by deployment
    /// wrappers that construct a config programmatically.
    pub fn with_webhooks(mut self, webhooks: WebhooksConfig) -> Self {
        self.webhooks = Some(webhooks);
        self
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn database_url(&self) -> &str {
        &self.database_url
    }

    pub fn artifact_max_bytes(&self) -> usize {
        self.artifact_max_bytes
    }

    pub fn artifact_retention_days(&self) -> i64 {
        self.artifact_retention_days
    }

    /// Returns the optional HMAC key for customer sheet links.
    pub fn customer_link_secret(&self) -> Option<&str> {
        self.customer_link_secret
            .as_ref()
            .map(|secret| secret.0.as_str())
    }

    pub fn managed_postgres_admin_url(&self) -> Option<&str> {
        self.managed_postgres_admin_url
            .as_ref()
            .map(|value| value.0.as_str())
    }

    pub fn secret_encryption_key(&self) -> Option<&str> {
        self.secret_encryption_key
            .as_ref()
            .map(|value| value.0.as_str())
    }

    /// Enables customer sheet links after validating a 32-byte minimum key.
    pub fn with_customer_link_secret(mut self, secret: impl Into<String>) -> Result<Self> {
        let secret = secret.into();
        if secret.len() < 32 {
            return Err(Error::Config(format!(
                "{CUSTOMER_LINK_SECRET_ENV} must contain at least 32 bytes"
            )));
        }
        self.customer_link_secret = Some(SecretValue(secret));
        Ok(self)
    }

    /// How many attempts may run at once.
    pub fn concurrency(&self) -> usize {
        self.concurrency
    }

    pub fn forgejo(&self) -> Option<&ForgejoConfig> {
        self.forgejo.as_ref()
    }

    pub fn model(&self) -> Option<&ModelConfig> {
        self.model.as_ref()
    }

    pub fn auth(&self) -> Option<&AuthConfig> {
        self.auth.as_ref()
    }

    pub fn operator_group(&self) -> Option<&str> {
        self.operator_group.as_deref()
    }

    pub fn webhooks(&self) -> Option<&WebhooksConfig> {
        self.webhooks.as_ref()
    }

    /// Normalised `owner/repo` of the repository workbench is built from, when
    /// configured. Unset means no repository is refused.
    pub fn factory_repository(&self) -> Option<&str> {
        self.factory_repository.as_deref()
    }

    pub fn run_timeout(&self) -> Duration {
        self.run_timeout
    }

    pub fn discovery_limits(&self) -> DiscoveryLimits {
        self.discovery_limits
    }

    pub fn model_budgets(&self) -> ModelBudgetLimits {
        self.model_budgets
    }

    pub fn model_gateway(&self) -> Option<&ModelGatewayConfig> {
        self.model_gateway.as_ref()
    }

    pub fn model_gateway_timeout(&self) -> Duration {
        self.model_gateway_timeout
    }

    pub fn sandboxed_agent(&self) -> bool {
        self.sandboxed_agent
    }

    pub fn model_gateway_agent_url(&self) -> Option<&str> {
        self.model_gateway_agent_url.as_deref()
    }

    pub fn with_model_gateway(
        mut self,
        gateway: ModelGatewayConfig,
        budgets: ModelBudgetLimits,
    ) -> Self {
        self.model_gateway = Some(gateway);
        self.model_budgets = budgets;
        self
    }

    pub fn paths(&self) -> Paths {
        Paths::new(self.data_dir.clone())
    }

    /// Verifies the `git` binary this process would run.
    pub fn check_git(&self) -> Result<()> {
        let path = std::env::var_os("PATH");
        check_git_available_with_path(path.as_deref())
    }
}

fn positive_usize(
    non_empty: &impl Fn(&str) -> Option<String>,
    variable: &str,
    default: usize,
) -> Result<usize> {
    let Some(value) = non_empty(variable) else {
        return Ok(default);
    };
    let parsed = value
        .parse::<usize>()
        .map_err(|_| Error::Config(format!("{variable} must be a whole number")))?;
    if parsed == 0 {
        return Err(Error::Config(format!(
            "{variable} must be greater than zero"
        )));
    }
    Ok(parsed)
}

/// Everything the pipeline writes lives in one data directory. Worktrees,
/// builds, and deployments are siblings so a worktree commit can never pick up
/// pipeline output.
#[derive(Debug, Clone)]
pub struct Paths {
    data_dir: PathBuf,
}

impl Paths {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn repos_dir(&self) -> PathBuf {
        self.data_dir.join("repos")
    }

    pub fn worktrees_dir(&self) -> PathBuf {
        self.data_dir.join("worktrees")
    }

    /// Checkout directory for one code workspace. Siblings are attempt
    /// worktrees, so neither tree is ever inside the other.
    pub fn workspace_dir(&self, id: crate::domain::CodeWorkspaceId) -> PathBuf {
        self.worktrees_dir().join(format!("ws-{id}"))
    }

    /// Cargo target directory for a workspace's checks. It lives outside the
    /// checkout so build output never enters a diff or a commit.
    pub fn checks_dir(&self, id: crate::domain::CodeWorkspaceId) -> PathBuf {
        self.data_dir.join("checks").join(id.to_string())
    }

    pub fn builds_dir(&self) -> PathBuf {
        self.data_dir.join("builds")
    }

    pub fn deployments_dir(&self) -> PathBuf {
        self.data_dir.join("deployments")
    }

    pub fn artifacts_dir(&self) -> PathBuf {
        self.data_dir.join("artifacts")
    }

    pub fn runs_dir(&self) -> PathBuf {
        self.data_dir.join("runs")
    }

    pub fn askpass_path(&self) -> PathBuf {
        self.data_dir.join("git-askpass.sh")
    }

    pub fn create_all(&self) -> Result<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        for dir in [
            self.repos_dir(),
            self.worktrees_dir(),
            self.builds_dir(),
            self.deployments_dir(),
            self.artifacts_dir(),
            self.runs_dir(),
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

pub fn check_git_available() -> Result<()> {
    let path = std::env::var_os("PATH");
    check_git_available_with_path(path.as_deref())
}

/// Probes `git --version` with an explicit `PATH`, so a caller can prove the
/// failure mode without touching the process environment.
pub fn check_git_available_with_path(path: Option<&OsStr>) -> Result<()> {
    let mut command = std::process::Command::new("git");
    command.arg("--version");
    if let Some(path) = path {
        command.env("PATH", path);
    }
    match command.output() {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => Err(Error::Config(format!(
            "git is not usable: `git --version` exited with {}",
            output.status
        ))),
        Err(err) => Err(Error::Config(format!(
            "git binary is required but could not be run: {err}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn config_with(pairs: &[(&str, &str)]) -> Result<Config> {
        let mut map: HashMap<String, String> = pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        map.entry(DATABASE_URL_ENV.to_string())
            .or_insert_with(|| "postgres://localhost/workbench".to_string());
        Config::from_lookup(|key| map.get(key).cloned())
    }

    #[test]
    fn repository_refs_reduce_to_a_lowercase_owner_and_repo() {
        for value in [
            "cedricziel/workbench",
            "CedricZiel/Workbench",
            "https://github.com/cedricziel/workbench",
            "https://github.com/cedricziel/workbench.git",
            "https://github.com/cedricziel/workbench.git/",
            "https://token@code.example:3000/CedricZiel/workbench/",
            "http://code.example/cedricziel/workbench.git?x=1#frag",
            "  cedricziel/workbench/  ",
        ] {
            assert_eq!(
                normalize_repository_ref(value),
                "cedricziel/workbench",
                "{value}"
            );
        }
    }

    #[test]
    fn repository_refs_canonicalise_encoding_case_and_empty_segments() {
        for value in [
            "https://code.58lab.org/cedricziel/workbench%2Egit",
            "https://code.58lab.org/cedricziel/%77orkbench",
            "https://code.58lab.org/%63edricziel/workbench",
            "https://code.58lab.org/cedricziel//workbench.git",
            "https://code.58lab.org/CedricZiel/WORKBENCH.GIT",
            "https://code.58lab.org/cedricziel/workbench.",
            "cedricziel%2Fworkbench",
        ] {
            assert_eq!(
                normalize_repository_ref(value),
                "cedricziel/workbench",
                "{value}"
            );
        }
    }

    #[test]
    fn repository_refs_decode_exactly_once_and_keep_invalid_escapes() {
        assert_eq!(
            normalize_repository_ref("acme/work%252Ebench"),
            "acme/work%2ebench"
        );
        for (value, expected) in [
            ("acme/work%2", "acme/work%2"),
            ("acme/work%zz", "acme/work%zz"),
            ("acme/work%", "acme/work%"),
            ("acme/work%+1", "acme/work%+1"),
        ] {
            assert_eq!(normalize_repository_ref(value), expected, "{value}");
        }
    }

    #[test]
    fn factory_repository_is_optional_and_normalised() {
        let unset = config_with(&[]).unwrap();
        assert_eq!(unset.factory_repository(), None);
        let blank = config_with(&[(FACTORY_REPOSITORY_ENV, "  ")]).unwrap();
        assert_eq!(blank.factory_repository(), None);

        let set = config_with(&[(
            FACTORY_REPOSITORY_ENV,
            "https://github.com/CedricZiel/Workbench.git",
        )])
        .unwrap();
        assert_eq!(set.factory_repository(), Some("cedricziel/workbench"));
    }

    #[test]
    fn factory_repository_must_name_an_owner_and_a_repo() {
        for value in ["workbench", "a/b/c", "https://github.com/", "/"] {
            let err = config_with(&[(FACTORY_REPOSITORY_ENV, value)]).unwrap_err();
            assert!(matches!(err, Error::Config(_)), "{value}: {err:?}");
            assert!(err.to_string().contains(FACTORY_REPOSITORY_ENV), "{err}");
        }
    }

    #[test]
    fn missing_database_url_is_a_config_error() {
        let err = Config::from_lookup(|_| None).unwrap_err();
        assert!(matches!(err, Error::Config(_)), "{err:?}");
        assert!(err.to_string().contains(DATABASE_URL_ENV), "{err}");
    }

    #[test]
    fn customer_link_secret_is_optional_but_must_be_at_least_32_bytes() {
        assert_eq!(config_with(&[]).unwrap().customer_link_secret(), None);
        assert_eq!(
            config_with(&[(CUSTOMER_LINK_SECRET_ENV, &"x".repeat(32))])
                .unwrap()
                .customer_link_secret(),
            Some("x".repeat(32).as_str())
        );
        let error = config_with(&[(CUSTOMER_LINK_SECRET_ENV, &"x".repeat(31))]).unwrap_err();
        assert!(error.to_string().contains(CUSTOMER_LINK_SECRET_ENV));
        assert!(!format!(
            "{:?}",
            config_with(&[(CUSTOMER_LINK_SECRET_ENV, &"x".repeat(32))]).unwrap()
        )
        .contains(&"x".repeat(32)));
    }

    #[test]
    fn managed_postgres_requires_a_valid_encryption_key_without_echoing_settings() {
        let admin_url = "postgres://admin:admin-secret@example.test/postgres";
        let error =
            config_with(&[(MANAGED_SERVICES_POSTGRES_ADMIN_URL_ENV, admin_url)]).unwrap_err();
        assert!(error.to_string().contains(SECRET_ENCRYPTION_KEY_ENV));
        assert!(!error.to_string().contains("admin-secret"));
        assert!(!error.to_string().contains(admin_url));

        let key = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [7; 32]);
        let config = config_with(&[
            (MANAGED_SERVICES_POSTGRES_ADMIN_URL_ENV, admin_url),
            (SECRET_ENCRYPTION_KEY_ENV, &key),
        ])
        .unwrap();
        let debug = format!("{config:?}");
        assert!(!debug.contains("admin-secret"));
        assert!(!debug.contains(&key));
    }

    #[test]
    fn concurrency_defaults_and_rejects_bad_values() {
        assert_eq!(config_with(&[]).unwrap().concurrency(), DEFAULT_CONCURRENCY);
        assert_eq!(
            config_with(&[(CONCURRENCY_ENV, "2")])
                .unwrap()
                .concurrency(),
            2
        );
        for bad in ["0", "many"] {
            let err = config_with(&[(CONCURRENCY_ENV, bad)]).unwrap_err();
            assert!(matches!(err, Error::Config(_)), "{bad}: {err:?}");
        }
    }

    #[test]
    fn discovery_limits_default_can_be_overridden_and_reject_zero() {
        let defaults = config_with(&[]).unwrap().discovery_limits();
        assert_eq!(defaults.max_personas_per_org(), 50);
        assert_eq!(defaults.max_stories_per_project(), 100);
        assert_eq!(defaults.max_jobs_per_project(), 40);

        let custom = config_with(&[(MAX_STORIES_PER_PROJECT_ENV, "2")])
            .unwrap()
            .discovery_limits();
        assert_eq!(custom.max_stories_per_project(), 2);

        for variable in [
            MAX_PERSONAS_PER_ORG_ENV,
            MAX_STORIES_PER_PROJECT_ENV,
            MAX_JOBS_PER_PROJECT_ENV,
        ] {
            for value in ["0", "many"] {
                let err = config_with(&[(variable, value)]).unwrap_err();
                assert!(matches!(err, Error::Config(_)), "{err:?}");
                assert!(err.to_string().contains(variable), "{err}");
            }
        }
    }

    #[test]
    fn model_budgets_are_unlimited_by_default_and_parse_all_ceilings() {
        let defaults = config_with(&[]).unwrap().model_budgets();
        assert_eq!(defaults.max_attempt_tokens(), None);
        assert_eq!(defaults.max_project_month_tokens(), None);
        assert_eq!(defaults.max_org_month_tokens(), None);

        let configured = config_with(&[
            (MODEL_MAX_TOKENS_PER_ATTEMPT_ENV, "1000"),
            (MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV, "5000"),
            (MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV, "10000"),
        ])
        .unwrap()
        .model_budgets();
        assert_eq!(configured.max_attempt_tokens(), Some(1000));
        assert_eq!(configured.max_project_month_tokens(), Some(5000));
        assert_eq!(configured.max_org_month_tokens(), Some(10000));
    }

    #[test]
    fn monthly_model_budgets_require_an_attempt_ceiling() {
        let err = config_with(&[(MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV, "10000")]).unwrap_err();
        assert!(err.to_string().contains(MODEL_MAX_TOKENS_PER_ATTEMPT_ENV));
    }

    #[test]
    fn model_gateway_settings_are_optional_until_enabled() {
        assert!(config_with(&[]).unwrap().model_gateway().is_none());
        let error = config_with(&[(MODEL_GATEWAY_ENABLED_ENV, "true")]).unwrap_err();
        assert!(error.to_string().contains(MODEL_MAX_TOKENS_PER_ATTEMPT_ENV));

        let enabled = [
            (MODEL_GATEWAY_ENABLED_ENV, "true"),
            (MODEL_MAX_TOKENS_PER_ATTEMPT_ENV, "1000"),
            (MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV, "10000"),
            (MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV, "20000"),
            (MODEL_GATEWAY_PROVIDER_ENV, "provider"),
            (MODEL_GATEWAY_MODEL_ENV, "model"),
            (MODEL_GATEWAY_BASE_URL_ENV, "https://models.example/v1"),
            (MODEL_GATEWAY_API_KEY_ENV, "upstream-key"),
            (
                MODEL_GATEWAY_SIGNING_SECRET_ENV,
                "01234567890123456789012345678901",
            ),
        ];
        let config = config_with(&enabled).unwrap();
        assert_eq!(config.model_gateway().unwrap().provider(), "provider");
        assert_eq!(config.model_gateway().unwrap().model(), "model");

        for (missing, _) in enabled.iter().skip(1) {
            let values = enabled
                .iter()
                .copied()
                .filter(|(key, _)| key != missing)
                .collect::<Vec<_>>();
            let error = config_with(&values).unwrap_err();
            assert!(error.to_string().contains(missing), "{missing}: {error}");
        }
    }

    #[test]
    fn sandboxed_agent_is_opt_in_and_requires_gateway_and_sandbox_settings() {
        let template = config_with(&[(MODEL_MAX_TOKENS_PER_ATTEMPT_ENV, "100")]).unwrap();
        assert!(!template.sandboxed_agent());
        assert_eq!(template.model_budgets().max_attempt_tokens(), Some(100));

        let missing_gateway = config_with(&[(CODING_AGENT_MODE_ENV, "sandboxed")]).unwrap_err();
        let missing_gateway_text = missing_gateway.to_string();
        for required in [
            MODEL_GATEWAY_ENABLED_ENV,
            MODEL_GATEWAY_PROVIDER_ENV,
            MODEL_GATEWAY_MODEL_ENV,
            MODEL_GATEWAY_BASE_URL_ENV,
            MODEL_GATEWAY_API_KEY_ENV,
            MODEL_GATEWAY_SIGNING_SECRET_ENV,
            MODEL_MAX_TOKENS_PER_ATTEMPT_ENV,
            MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV,
            MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV,
            MODEL_GATEWAY_AGENT_URL_ENV,
            DOCKER_API_URL_ENV,
        ] {
            assert!(
                missing_gateway_text.contains(required),
                "{required}: {missing_gateway_text}"
            );
        }

        let with_gateway = [
            (CODING_AGENT_MODE_ENV, "sandboxed"),
            (MODEL_GATEWAY_ENABLED_ENV, "true"),
            (MODEL_MAX_TOKENS_PER_ATTEMPT_ENV, "100"),
            (MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV, "1000"),
            (MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV, "2000"),
            (MODEL_GATEWAY_PROVIDER_ENV, "provider"),
            (MODEL_GATEWAY_MODEL_ENV, "model"),
            (MODEL_GATEWAY_BASE_URL_ENV, "https://models.example/v1"),
            (MODEL_GATEWAY_API_KEY_ENV, "upstream-key"),
            (
                MODEL_GATEWAY_SIGNING_SECRET_ENV,
                "01234567890123456789012345678901",
            ),
        ];
        let missing_sandbox = config_with(&with_gateway).unwrap_err();
        let missing_text = missing_sandbox.to_string();
        for required in [
            DOCKER_API_URL_ENV,
            SANDBOX_RUNTIME_ENV,
            SANDBOX_IMAGE_ENV,
            SANDBOX_NETWORK_ENV,
            SANDBOX_ALLOWED_DESTINATIONS_ENV,
        ] {
            assert!(
                missing_text.contains(required),
                "{required}: {missing_text}"
            );
        }

        let mut complete = with_gateway.to_vec();
        complete.extend([
            (
                MODEL_GATEWAY_AGENT_URL_ENV,
                "http://workbench:8787/model-gateway/v1",
            ),
            ("WORKBENCH_DOCKER_API_URL", "https://docker.example"),
            ("WORKBENCH_SANDBOX_RUNTIME", "runsc"),
            (
                "WORKBENCH_SANDBOX_IMAGE",
                "opencode@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            ),
            ("WORKBENCH_SANDBOX_NETWORK", "coding-agent"),
            ("WORKBENCH_SANDBOX_ALLOWED_DESTINATIONS", "workbench,forge"),
        ]);
        let sandboxed = config_with(&complete).unwrap();
        assert!(sandboxed.sandboxed_agent());
        assert_eq!(
            sandboxed.model_gateway_agent_url(),
            Some("http://workbench:8787/model-gateway/v1")
        );
        assert_eq!(sandboxed.model_budgets().max_attempt_tokens(), Some(100));
    }

    #[test]
    fn sandbox_credential_lifetime_covers_wall_clock_and_startup_margin() {
        assert_eq!(
            SANDBOX_CREDENTIAL_LIFETIME_SECS,
            DEFAULT_SANDBOX_WALL_CLOCK_SECS + SANDBOX_CREDENTIAL_STARTUP_MARGIN_SECS
        );
    }

    #[test]
    fn coding_agent_mode_rejects_unknown_values() {
        let error = config_with(&[(CODING_AGENT_MODE_ENV, "auto")]).unwrap_err();
        assert!(error.to_string().contains(CODING_AGENT_MODE_ENV));
    }

    #[test]
    fn model_gateway_reports_all_missing_settings_together() {
        let error = config_with(&[(MODEL_GATEWAY_ENABLED_ENV, "true")]).unwrap_err();
        for variable in [
            MODEL_MAX_TOKENS_PER_ATTEMPT_ENV,
            MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV,
            MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV,
            MODEL_GATEWAY_PROVIDER_ENV,
            MODEL_GATEWAY_MODEL_ENV,
            MODEL_GATEWAY_BASE_URL_ENV,
            MODEL_GATEWAY_API_KEY_ENV,
            MODEL_GATEWAY_SIGNING_SECRET_ENV,
        ] {
            assert!(error.to_string().contains(variable), "{variable}: {error}");
        }
    }

    #[test]
    fn model_gateway_rejects_a_31_byte_signing_secret() {
        let error = ModelGatewayConfig::new(
            "provider",
            "model",
            "https://models.example/v1",
            "upstream-key",
            "0123456789012345678901234567890",
        )
        .unwrap_err();
        assert!(error.to_string().contains("at least 32 bytes"));
    }

    #[test]
    fn model_gateway_timeout_defaults_and_parses_seconds() {
        assert_eq!(
            config_with(&[]).unwrap().model_gateway_timeout(),
            Duration::from_secs(DEFAULT_MODEL_GATEWAY_TIMEOUT_SECS)
        );
        assert_eq!(
            config_with(&[(MODEL_GATEWAY_TIMEOUT_SECS_ENV, "45")])
                .unwrap()
                .model_gateway_timeout(),
            Duration::from_secs(45)
        );
    }

    #[test]
    fn model_budget_arithmetic_checks_the_exact_boundary_and_overflow() {
        assert!(crate::domain::can_reserve(Some(100), 30, 20, 50));
        assert!(!crate::domain::can_reserve(Some(100), 30, 20, 51));
        assert!(!crate::domain::can_reserve(Some(i64::MAX), i64::MAX, 1, 0));
        assert!(!crate::domain::can_reserve(Some(100), -1, 0, 0));
    }

    #[test]
    fn database_url_is_read_from_the_environment() {
        let config = config_with(&[(DATABASE_URL_ENV, "postgres://db/workbench")]).unwrap();
        assert_eq!(config.database_url(), "postgres://db/workbench");
    }

    #[test]
    fn defaults_to_local_mode_in_dot_workbench() {
        let config = config_with(&[]).unwrap();
        assert_eq!(config.data_dir(), Path::new(DEFAULT_DATA_DIR));
        assert!(config.forgejo().is_none());
        assert_eq!(config.artifact_max_bytes(), DEFAULT_ARTIFACT_MAX_BYTES);
        assert_eq!(
            config.artifact_retention_days(),
            DEFAULT_ARTIFACT_RETENTION_DAYS
        );
    }

    #[test]
    fn artifact_limits_use_documented_names_and_reject_non_positive_values() {
        let custom = config_with(&[
            (ARTIFACT_MAX_BYTES_ENV, "1024"),
            (ARTIFACT_RETENTION_DAYS_ENV, "7"),
        ])
        .unwrap();
        assert_eq!(custom.artifact_max_bytes(), 1024);
        assert_eq!(custom.artifact_retention_days(), 7);
        for (variable, value) in [
            (ARTIFACT_MAX_BYTES_ENV, "0"),
            (ARTIFACT_MAX_BYTES_ENV, "many"),
            (ARTIFACT_RETENTION_DAYS_ENV, "0"),
            (ARTIFACT_RETENTION_DAYS_ENV, "many"),
        ] {
            let error = config_with(&[(variable, value)]).unwrap_err();
            assert!(error.to_string().contains(variable), "{error}");
        }
    }

    #[test]
    fn local_mode_ignores_unset_forgejo_variables() {
        let config = config_with(&[(DATA_DIR_ENV, "/srv/workbench")]).unwrap();
        assert_eq!(config.data_dir(), Path::new("/srv/workbench"));
        assert!(config.forgejo().is_none());
    }

    #[test]
    fn forgejo_mode_applies_the_repo_prefix_default() {
        let config = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test/"),
            (FORGEJO_OWNER_ENV, "acme"),
            (FORGEJO_TOKEN_ENV, "secret"),
        ])
        .unwrap();
        let forgejo = config.forgejo().unwrap();
        assert_eq!(forgejo.host(), "https://code.example.test");
        assert_eq!(forgejo.owner(), "acme");
        assert_eq!(forgejo.repo_prefix(), DEFAULT_REPO_PREFIX);
    }

    #[test]
    fn public_host_is_optional_and_trimmed() {
        let base = [
            (FORGEJO_HOST_ENV, "http://192.168.178.6:30142"),
            (FORGEJO_OWNER_ENV, "acme"),
            (FORGEJO_TOKEN_ENV, "secret"),
        ];
        let config = config_with(&base).unwrap();
        assert_eq!(config.forgejo().unwrap().public_host(), None);

        let mut with_public = base.to_vec();
        with_public.push((FORGEJO_PUBLIC_HOST_ENV, " https://code.example.test/ "));
        let config = config_with(&with_public).unwrap();
        let forgejo = config.forgejo().unwrap();
        assert_eq!(forgejo.public_host(), Some("https://code.example.test"));
        assert_eq!(forgejo.host(), "http://192.168.178.6:30142");
    }

    #[test]
    fn public_host_must_be_an_http_url() {
        let err = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test"),
            (FORGEJO_OWNER_ENV, "acme"),
            (FORGEJO_TOKEN_ENV, "secret"),
            (FORGEJO_PUBLIC_HOST_ENV, "code.example.test"),
        ])
        .unwrap_err();
        assert!(err.to_string().contains(FORGEJO_PUBLIC_HOST_ENV), "{err}");
    }

    #[test]
    fn forgejo_mode_accepts_an_explicit_prefix() {
        let config = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test"),
            (FORGEJO_OWNER_ENV, "acme"),
            (FORGEJO_PREFIX_ENV, "app-"),
            (FORGEJO_TOKEN_ENV, "secret"),
        ])
        .unwrap();
        assert_eq!(config.forgejo().unwrap().repo_prefix(), "app-");
    }

    #[test]
    fn host_without_owner_is_rejected() {
        let err = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test"),
            (FORGEJO_TOKEN_ENV, "secret"),
        ])
        .unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert!(err.to_string().contains(FORGEJO_OWNER_ENV));
    }

    #[test]
    fn host_without_token_is_rejected() {
        let err = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test"),
            (FORGEJO_OWNER_ENV, "acme"),
        ])
        .unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert!(err.to_string().contains(FORGEJO_TOKEN_ENV));
    }

    #[test]
    fn token_is_redacted_from_debug_output() {
        let config = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test"),
            (FORGEJO_OWNER_ENV, "acme"),
            (FORGEJO_TOKEN_ENV, "super-secret-token"),
        ])
        .unwrap();
        let rendered = format!("{config:?}");
        assert!(!rendered.contains("super-secret-token"), "{rendered}");
        assert!(rendered.contains("<redacted>"));
    }

    #[test]
    fn model_is_absent_by_default() {
        let config = config_with(&[]).unwrap();
        assert!(config.model().is_none());
        assert!(Config::local("/tmp/workbench", "postgres://localhost/w")
            .model()
            .is_none());
    }

    #[test]
    fn complete_model_config_is_read() {
        let config = config_with(&[
            (MODEL_BASE_URL_ENV, "https://ai.example.test/v1/"),
            (MODEL_NAME_ENV, "deepseek-v4.1-flash"),
            (MODEL_API_KEY_ENV, "super-secret-key"),
        ])
        .unwrap();
        let model = config.model().unwrap();
        assert_eq!(model.base_url(), "https://ai.example.test/v1");
        assert_eq!(model.model(), "deepseek-v4.1-flash");
        assert_eq!(
            model.timeout(),
            Duration::from_secs(DEFAULT_MODEL_TIMEOUT_SECS)
        );
    }

    #[test]
    fn partial_model_config_is_rejected() {
        let err = config_with(&[
            (MODEL_BASE_URL_ENV, "https://ai.example.test/v1"),
            (MODEL_NAME_ENV, "deepseek-v4.1-flash"),
        ])
        .unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert!(err.to_string().contains(MODEL_API_KEY_ENV));
    }

    #[test]
    fn model_key_is_redacted_from_debug_output() {
        let config = config_with(&[
            (MODEL_BASE_URL_ENV, "https://ai.example.test/v1"),
            (MODEL_NAME_ENV, "deepseek-v4.1-flash"),
            (MODEL_API_KEY_ENV, "super-secret-key"),
        ])
        .unwrap();
        let rendered = format!("{config:?}");
        assert!(!rendered.contains("super-secret-key"), "{rendered}");
        assert!(rendered.contains("<redacted>"));
    }

    #[test]
    fn model_timeout_must_be_positive_number() {
        for value in ["soon", "0"] {
            let err = config_with(&[
                (MODEL_BASE_URL_ENV, "https://ai.example.test/v1"),
                (MODEL_NAME_ENV, "deepseek-v4.1-flash"),
                (MODEL_API_KEY_ENV, "super-secret-key"),
                (MODEL_TIMEOUT_ENV, value),
            ])
            .unwrap_err();
            assert!(matches!(err, Error::Config(_)), "{value}: {err}");
        }
    }

    #[test]
    fn auth_is_disabled_by_default() {
        let config = config_with(&[]).unwrap();
        assert!(config.auth().is_none());
        assert!(Config::local("/tmp/workbench", "postgres://localhost/w")
            .auth()
            .is_none());
    }

    #[test]
    fn complete_oidc_config_applies_defaults() {
        let config = config_with(&[
            (AUTH_MODE_ENV, "oidc"),
            (
                AUTH_ISSUER_ENV,
                "https://idm.example.test/oauth2/openid/workbench/",
            ),
            (AUTH_CLIENT_ID_ENV, "workbench"),
            (AUTH_CLIENT_SECRET_ENV, "super-secret"),
            (
                AUTH_REDIRECT_URL_ENV,
                "https://workbench.example.test/auth/callback",
            ),
        ])
        .unwrap();
        let auth = config.auth().unwrap();
        assert_eq!(
            auth.oidc().issuer(),
            "https://idm.example.test/oauth2/openid/workbench"
        );
        assert_eq!(auth.oidc().client_id(), "workbench");
        assert_eq!(
            auth.oidc().scopes(),
            ["openid", "profile", "email", "groups"]
        );
        assert_eq!(
            auth.session_ttl(),
            Duration::from_secs(DEFAULT_AUTH_SESSION_TTL_SECS)
        );
        assert!(auth.cookie_secure());
    }

    #[test]
    fn oidc_config_reads_optional_settings() {
        let config = config_with(&[
            (AUTH_MODE_ENV, "oidc"),
            (
                AUTH_ISSUER_ENV,
                "https://idm.example.test/oauth2/openid/workbench",
            ),
            (AUTH_CLIENT_ID_ENV, "workbench"),
            (AUTH_CLIENT_SECRET_ENV, "super-secret"),
            (AUTH_REDIRECT_URL_ENV, "http://localhost:8787/auth/callback"),
            (AUTH_POST_LOGOUT_REDIRECT_URL_ENV, "http://localhost:8787/"),
            (AUTH_SCOPES_ENV, "openid, profile  groups"),
            (AUTH_SESSION_TTL_ENV, "120"),
            (AUTH_COOKIE_SECURE_ENV, "false"),
        ])
        .unwrap();
        let auth = config.auth().unwrap();
        assert_eq!(auth.oidc().scopes(), ["openid", "profile", "groups"]);
        assert_eq!(
            auth.oidc().post_logout_redirect_url(),
            Some("http://localhost:8787/")
        );
        assert_eq!(auth.session_ttl(), Duration::from_secs(120));
        assert!(!auth.cookie_secure());
    }

    #[test]
    fn every_required_oidc_variable_is_enforced() {
        let base = [
            (AUTH_MODE_ENV, "oidc"),
            (
                AUTH_ISSUER_ENV,
                "https://idm.example.test/oauth2/openid/workbench",
            ),
            (AUTH_CLIENT_ID_ENV, "workbench"),
            (AUTH_CLIENT_SECRET_ENV, "super-secret"),
            (
                AUTH_REDIRECT_URL_ENV,
                "https://workbench.example.test/auth/callback",
            ),
        ];
        for required in OIDC_REQUIRED {
            let pairs = base
                .iter()
                .copied()
                .filter(|(key, _)| *key != required)
                .collect::<Vec<_>>();
            let err = config_with(&pairs).unwrap_err();
            assert!(err.to_string().contains(required), "{required}: {err}");
        }
    }

    #[test]
    fn unknown_auth_mode_is_rejected() {
        let err = config_with(&[(AUTH_MODE_ENV, "saml")]).unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert!(err.to_string().contains("disabled` or `oidc"));
    }

    #[test]
    fn operator_group_requires_oidc_and_trims_whitespace() {
        assert!(matches!(
            config_with(&[(OPERATOR_GROUP_ENV, "operators")]),
            Err(Error::Config(_))
        ));
        let config = config_with(&[
            (AUTH_MODE_ENV, "oidc"),
            (AUTH_ISSUER_ENV, "https://idm.example.test/oidc"),
            (AUTH_CLIENT_ID_ENV, "workbench"),
            (AUTH_CLIENT_SECRET_ENV, "secret"),
            (AUTH_REDIRECT_URL_ENV, "https://workbench.test/callback"),
            (OPERATOR_GROUP_ENV, " operators "),
        ])
        .unwrap();
        assert_eq!(config.operator_group(), Some("operators"));
        for value in ["", "   "] {
            assert!(matches!(
                config_with(&[(OPERATOR_GROUP_ENV, value)]),
                Err(Error::Config(_))
            ));
        }
    }

    #[test]
    fn auth_variables_without_the_mode_are_rejected() {
        let err = config_with(&[(
            AUTH_ISSUER_ENV,
            "https://idm.example.test/oauth2/openid/workbench",
        )])
        .unwrap_err();
        assert!(err.to_string().contains(AUTH_MODE_ENV));
    }

    #[test]
    fn oidc_secret_is_redacted() {
        let config = config_with(&[
            (AUTH_MODE_ENV, "oidc"),
            (
                AUTH_ISSUER_ENV,
                "https://idm.example.test/oauth2/openid/workbench",
            ),
            (AUTH_CLIENT_ID_ENV, "workbench"),
            (AUTH_CLIENT_SECRET_ENV, "super-secret"),
            (
                AUTH_REDIRECT_URL_ENV,
                "https://workbench.example.test/auth/callback",
            ),
        ])
        .unwrap();
        let rendered = format!("{config:?}");
        assert!(!rendered.contains("super-secret"), "{rendered}");
        assert!(rendered.contains("<redacted>"));
    }

    #[test]
    fn invalid_session_ttl_and_cookie_secure_are_rejected() {
        for (key, value) in [
            (AUTH_SESSION_TTL_ENV, "0"),
            (AUTH_SESSION_TTL_ENV, "soon"),
            (AUTH_COOKIE_SECURE_ENV, "yes"),
        ] {
            let err = config_with(&[
                (AUTH_MODE_ENV, "oidc"),
                (
                    AUTH_ISSUER_ENV,
                    "https://idm.example.test/oauth2/openid/workbench",
                ),
                (AUTH_CLIENT_ID_ENV, "workbench"),
                (AUTH_CLIENT_SECRET_ENV, "super-secret"),
                (
                    AUTH_REDIRECT_URL_ENV,
                    "https://workbench.example.test/auth/callback",
                ),
                (key, value),
            ])
            .unwrap_err();
            assert!(matches!(err, Error::Config(_)), "{key}={value}: {err}");
        }
    }

    #[test]
    fn every_path_lives_in_the_data_directory() {
        let paths = Paths::new("/srv/workbench");
        let data_dir = Path::new("/srv/workbench");
        let worktrees = paths.worktrees_dir();

        for path in [
            paths.repos_dir(),
            paths.worktrees_dir(),
            paths.builds_dir(),
            paths.deployments_dir(),
            paths.runs_dir(),
            paths.askpass_path(),
        ] {
            assert!(path.starts_with(data_dir), "{path:?} escaped the data dir");
        }

        for path in [
            paths.repos_dir(),
            paths.builds_dir(),
            paths.deployments_dir(),
            paths.runs_dir(),
            paths.askpass_path(),
        ] {
            assert!(
                !path.starts_with(&worktrees),
                "{path:?} must not live inside the worktrees directory"
            );
        }
    }

    #[test]
    fn create_all_creates_the_layout() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("data"));
        paths.create_all().unwrap();
        for path in [
            paths.repos_dir(),
            paths.worktrees_dir(),
            paths.builds_dir(),
            paths.deployments_dir(),
            paths.runs_dir(),
        ] {
            assert!(path.is_dir(), "{path:?} missing");
        }
    }

    #[test]
    fn missing_git_binary_is_a_config_error() {
        let empty = tempfile::tempdir().unwrap();
        let err = check_git_available_with_path(Some(empty.path().as_os_str())).unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert!(err.to_string().contains("git"), "{err}");
    }

    #[test]
    fn installed_git_is_detected() {
        check_git_available().unwrap();
    }

    #[test]
    fn webhooks_are_absent_by_default() {
        let config = config_with(&[]).unwrap();
        assert!(config.webhooks().is_none());
        assert!(
            Config::local("/tmp/workbench", "postgres://localhost/workbench")
                .webhooks()
                .is_none()
        );
    }

    #[test]
    fn forgejo_webhooks_require_the_repository_settings() {
        let err = config_with(&[(FORGEJO_WEBHOOK_SECRET_ENV, "hook-secret")]).unwrap_err();
        assert!(matches!(err, Error::Config(_)));
        assert!(err.to_string().contains(FORGEJO_HOST_ENV), "{err}");

        let config = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test"),
            (FORGEJO_OWNER_ENV, "acme"),
            (FORGEJO_TOKEN_ENV, "token"),
            (FORGEJO_WEBHOOK_SECRET_ENV, "hook-secret"),
        ])
        .unwrap();
        let webhook = config.webhooks().unwrap().forgejo().unwrap();
        assert_eq!(webhook.owner(), "acme");
        assert_eq!(webhook.secret(), "hook-secret");
    }

    #[test]
    fn github_webhooks_apply_the_default_hosts() {
        let config = config_with(&[
            (GITHUB_WEBHOOK_SECRET_ENV, "hook-secret"),
            (GITHUB_OWNER_ENV, "acme"),
            (GITHUB_TOKEN_ENV, "gh-token"),
        ])
        .unwrap();
        let webhook = config.webhooks().unwrap().github().unwrap();
        assert_eq!(webhook.owner(), "acme");
        assert_eq!(webhook.token(), "gh-token");
        assert_eq!(webhook.webhook_secret(), "hook-secret");
        assert_eq!(webhook.api_url(), DEFAULT_GITHUB_API_URL);
        assert_eq!(webhook.clone_url(), DEFAULT_GITHUB_CLONE_URL);
    }

    #[test]
    fn github_webhooks_require_owner_and_token() {
        for missing in [GITHUB_OWNER_ENV, GITHUB_TOKEN_ENV] {
            let pairs = [
                (GITHUB_WEBHOOK_SECRET_ENV, "hook-secret"),
                (GITHUB_OWNER_ENV, "acme"),
                (GITHUB_TOKEN_ENV, "gh-token"),
            ]
            .into_iter()
            .filter(|(key, _)| *key != missing)
            .collect::<Vec<_>>();
            let err = config_with(&pairs).unwrap_err();
            assert!(err.to_string().contains(missing), "{missing}: {err}");
        }
    }

    #[test]
    fn github_variables_without_a_secret_are_rejected() {
        let err = config_with(&[(GITHUB_OWNER_ENV, "acme")]).unwrap_err();
        assert!(err.to_string().contains(GITHUB_WEBHOOK_SECRET_ENV), "{err}");
    }

    #[test]
    fn invalid_github_urls_are_rejected() {
        for (key, value) in [
            (GITHUB_API_URL_ENV, "api.github.com"),
            (GITHUB_CLONE_URL_ENV, "ftp://github.com"),
        ] {
            let err = config_with(&[
                (GITHUB_WEBHOOK_SECRET_ENV, "hook-secret"),
                (GITHUB_OWNER_ENV, "acme"),
                (GITHUB_TOKEN_ENV, "gh-token"),
                (key, value),
            ])
            .unwrap_err();
            assert!(err.to_string().contains(key), "{key}: {err}");
        }
    }

    #[test]
    fn webhook_secrets_are_redacted() {
        let config = config_with(&[
            (FORGEJO_HOST_ENV, "https://code.example.test"),
            (FORGEJO_OWNER_ENV, "acme"),
            (FORGEJO_TOKEN_ENV, "forgejo-token"),
            (FORGEJO_WEBHOOK_SECRET_ENV, "forgejo-hook-secret"),
            (GITHUB_WEBHOOK_SECRET_ENV, "github-hook-secret"),
            (GITHUB_OWNER_ENV, "acme"),
            (GITHUB_TOKEN_ENV, "github-token"),
        ])
        .unwrap();
        let rendered = format!("{config:?}");
        for secret in [
            "forgejo-hook-secret",
            "github-hook-secret",
            "forgejo-token",
            "github-token",
        ] {
            assert!(!rendered.contains(secret), "{rendered}");
        }
        assert!(rendered.contains("<redacted>"));
    }

    #[test]
    fn run_timeout_defaults_and_rejects_invalid_values() {
        assert_eq!(
            config_with(&[]).unwrap().run_timeout(),
            Duration::from_secs(DEFAULT_RUN_TIMEOUT_SECS)
        );
        assert_eq!(
            config_with(&[(RUN_TIMEOUT_ENV, "30")])
                .unwrap()
                .run_timeout(),
            Duration::from_secs(30)
        );
        for value in ["0", "soon"] {
            let err = config_with(&[(RUN_TIMEOUT_ENV, value)]).unwrap_err();
            assert!(err.to_string().contains(RUN_TIMEOUT_ENV), "{value}: {err}");
        }
    }
}
