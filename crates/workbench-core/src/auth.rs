use crate::{Error, Result};
use async_trait::async_trait;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

/// Name of the browser session cookie. The value is an opaque random token;
/// only its hash is stored.
pub const SESSION_COOKIE: &str = "workbench_session";
/// How long a login may sit between redirect and callback.
pub const DEFAULT_LOGIN_TTL_SECS: i64 = 600;
const MAX_PENDING_LOGINS: usize = 1024;

/// The authenticated principal. API tokens get `api:<name>` as their subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub subject: String,
    pub username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default)]
    pub groups: Vec<String>,
}

impl Identity {
    pub fn api(name: impl Into<String>) -> Self {
        let name = name.into();
        Self {
            subject: format!("api:{name}"),
            username: name,
            email: None,
            display_name: None,
            groups: vec!["api".to_string()],
        }
    }
}

/// A persisted browser session. `token_hash` is the SHA-256 hex digest of the
/// cookie value, never the value itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub token_hash: String,
    pub identity: Identity,
    #[serde(default)]
    pub id_token: Option<String>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

impl Session {
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at <= now
    }
}

/// Server-side state for one in-flight authorization code flow.
#[derive(Debug, Clone)]
pub struct PendingLogin {
    pub nonce: String,
    pub code_verifier: String,
    pub return_to: String,
    pub created_at: DateTime<Utc>,
}

/// What an [`AuthProvider`] hands back when a login starts.
#[derive(Debug, Clone)]
pub struct AuthorizationStart {
    pub url: String,
    pub state: String,
    pub nonce: String,
    pub code_verifier: String,
}

/// What an [`AuthProvider`] produces after a verified callback.
#[derive(Debug, Clone)]
pub struct CompletedLogin {
    pub identity: Identity,
    pub id_token: Option<String>,
}

/// Credential material extracted from an HTTP request.
#[derive(Debug, Clone, Default)]
pub struct RequestCredentials {
    pub authorization: Option<String>,
    pub cookie: Option<String>,
}

/// A login provider. OIDC is the only implementation in this change; adding a
/// different redirect-based provider means another implementation and one
/// wiring line.
#[async_trait]
pub trait AuthProvider: Send + Sync {
    fn name(&self) -> &'static str;
    /// Issuer used for MCP protected-resource metadata, when the provider has one.
    fn issuer(&self) -> Option<&str> {
        None
    }
    async fn begin(&self) -> Result<AuthorizationStart>;
    async fn complete(&self, code: &str, pending: &PendingLogin) -> Result<CompletedLogin>;
    async fn logout_url(&self, id_token: Option<&str>) -> Option<String>;
}

/// Resolves one credential type from a request. Authenticators are tried in
/// order and the first identity wins.
#[async_trait]
pub trait Authenticator: Send + Sync {
    fn name(&self) -> &'static str;
    async fn authenticate(&self, credentials: &RequestCredentials) -> Result<Option<Identity>>;
}

/// Persistence boundary for browser sessions.
#[async_trait]
pub trait SessionStore: Send + Sync {
    async fn insert_session(&self, session: Session) -> Result<()>;
    async fn get_session(&self, token_hash: &str) -> Result<Option<Session>>;
    async fn delete_session(&self, token_hash: &str) -> Result<()>;
    async fn prune_expired_sessions(&self, now: DateTime<Utc>) -> Result<usize>;
}

/// A named API token. The value is redacted from `Debug` so configuration can
/// be logged safely.
#[derive(Clone)]
pub struct ApiToken {
    name: String,
    token: String,
}

impl ApiToken {
    pub fn new(name: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            token: token.into(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn token(&self) -> &str {
        &self.token
    }
}

impl fmt::Debug for ApiToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiToken")
            .field("name", &self.name)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// Authenticates `Authorization: Bearer <token>` against configured tokens.
pub struct BearerAuthenticator {
    tokens: Vec<ApiToken>,
}

impl BearerAuthenticator {
    pub fn new(tokens: Vec<ApiToken>) -> Self {
        Self { tokens }
    }
}

#[async_trait]
impl Authenticator for BearerAuthenticator {
    fn name(&self) -> &'static str {
        "bearer"
    }

    async fn authenticate(&self, credentials: &RequestCredentials) -> Result<Option<Identity>> {
        let Some(header) = credentials.authorization.as_deref() else {
            return Ok(None);
        };
        let Some((scheme, value)) = header.split_once(' ') else {
            return Ok(None);
        };
        if !scheme.eq_ignore_ascii_case("bearer") {
            return Ok(None);
        }
        let presented = value.trim();
        if presented.is_empty() {
            return Ok(None);
        }
        for token in &self.tokens {
            if constant_time_eq(presented.as_bytes(), token.token().as_bytes()) {
                return Ok(Some(Identity::api(token.name())));
            }
        }
        Ok(None)
    }
}

/// Authenticates the session cookie against the session store.
pub struct SessionAuthenticator {
    sessions: Arc<dyn SessionStore>,
}

impl SessionAuthenticator {
    pub fn new(sessions: Arc<dyn SessionStore>) -> Self {
        Self { sessions }
    }
}

#[async_trait]
impl Authenticator for SessionAuthenticator {
    fn name(&self) -> &'static str {
        "session"
    }

    async fn authenticate(&self, credentials: &RequestCredentials) -> Result<Option<Identity>> {
        let Some(cookie) = credentials.cookie.as_deref() else {
            return Ok(None);
        };
        let Some(token) = cookie_value(cookie, SESSION_COOKIE) else {
            return Ok(None);
        };
        if token.is_empty() {
            return Ok(None);
        }
        let token_hash = hash_session_token(token);
        let Some(session) = self.sessions.get_session(&token_hash).await? else {
            return Ok(None);
        };
        if session.is_expired(crate::domain::now()) {
            self.sessions.delete_session(&token_hash).await?;
            return Ok(None);
        }
        Ok(Some(session.identity))
    }
}

/// Outcome of a completed login that the HTTP layer turns into a cookie.
#[derive(Debug, Clone)]
pub struct LoginCompletion {
    pub token: String,
    pub identity: Identity,
    pub return_to: String,
}

/// Ties a provider, a session store, and ordered authenticators together. All
/// surfaces go through this value; none of them know which provider is behind
/// it.
pub struct AuthService {
    provider: Arc<dyn AuthProvider>,
    sessions: Arc<dyn SessionStore>,
    authenticators: Vec<Arc<dyn Authenticator>>,
    pending: Mutex<HashMap<String, PendingLogin>>,
    session_ttl: ChronoDuration,
    login_ttl: ChronoDuration,
    cookie_secure: bool,
}

impl AuthService {
    pub fn new(
        provider: Arc<dyn AuthProvider>,
        sessions: Arc<dyn SessionStore>,
        authenticators: Vec<Arc<dyn Authenticator>>,
        session_ttl: Duration,
        cookie_secure: bool,
    ) -> Self {
        let session_ttl = ChronoDuration::from_std(session_ttl)
            .unwrap_or_else(|_| ChronoDuration::hours(8))
            .max(ChronoDuration::seconds(1));
        Self {
            provider,
            sessions,
            authenticators,
            pending: Mutex::new(HashMap::new()),
            session_ttl,
            login_ttl: ChronoDuration::seconds(DEFAULT_LOGIN_TTL_SECS),
            cookie_secure,
        }
    }

    /// Test hook: shortens the window in which a login callback is accepted.
    #[doc(hidden)]
    pub fn with_login_ttl(mut self, ttl: Duration) -> Self {
        self.login_ttl = ChronoDuration::from_std(ttl)
            .unwrap_or_else(|_| ChronoDuration::seconds(1))
            .max(ChronoDuration::milliseconds(1));
        self
    }

    pub fn provider_name(&self) -> &'static str {
        self.provider.name()
    }

    pub fn issuer(&self) -> Option<&str> {
        self.provider.issuer()
    }

    pub fn cookie_secure(&self) -> bool {
        self.cookie_secure
    }

    pub fn session_ttl(&self) -> Duration {
        self.session_ttl
            .to_std()
            .unwrap_or_else(|_| Duration::from_secs(1))
    }

    pub fn pending_len(&self) -> usize {
        self.pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .len()
    }

    /// Starts a login and returns the provider URL to redirect to. The return
    /// path is stored server-side with the state.
    pub async fn begin_login(&self, return_to: &str) -> Result<String> {
        let start = self.provider.begin().await?;
        let return_to = sanitize_return_to(return_to);
        let now = Utc::now();
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        pending.retain(|_, login| now - login.created_at <= self.login_ttl);
        if pending.len() >= MAX_PENDING_LOGINS {
            return Err(Error::Auth(
                "too many pending logins; try again in a moment".into(),
            ));
        }
        pending.insert(
            start.state,
            PendingLogin {
                nonce: start.nonce,
                code_verifier: start.code_verifier,
                return_to,
                created_at: now,
            },
        );
        Ok(start.url)
    }

    /// Consumes the state, exchanges the code, and persists a session.
    pub async fn complete_login(&self, code: &str, state: &str) -> Result<LoginCompletion> {
        let pending = self.take_pending(state)?;
        let completed = self.provider.complete(code, &pending).await?;
        let token = random_session_token();
        let now = Utc::now();
        let session = Session {
            token_hash: hash_session_token(&token),
            identity: completed.identity.clone(),
            id_token: completed.id_token,
            created_at: now,
            expires_at: now + self.session_ttl,
        };
        self.sessions.insert_session(session).await?;
        Ok(LoginCompletion {
            token,
            identity: completed.identity,
            return_to: pending.return_to,
        })
    }

    fn take_pending(&self, state: &str) -> Result<PendingLogin> {
        let now = Utc::now();
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(login) = pending.remove(state) else {
            return Err(Error::AuthState("login state is invalid or expired".into()));
        };
        if now - login.created_at > self.login_ttl {
            return Err(Error::AuthState("login state is invalid or expired".into()));
        }
        Ok(login)
    }

    pub async fn authenticate(&self, credentials: &RequestCredentials) -> Result<Option<Identity>> {
        for authenticator in &self.authenticators {
            if let Some(identity) = authenticator.authenticate(credentials).await? {
                return Ok(Some(identity));
            }
        }
        Ok(None)
    }

    /// Deletes the session and returns its ID token, if one was stored, so the
    /// caller can ask the provider to end its session too.
    pub async fn logout(&self, token: &str) -> Result<Option<String>> {
        let token_hash = hash_session_token(token);
        let session = self.sessions.get_session(&token_hash).await?;
        self.sessions.delete_session(&token_hash).await?;
        Ok(session.and_then(|session| session.id_token))
    }

    pub async fn logout_url(&self, id_token: Option<&str>) -> Option<String> {
        self.provider.logout_url(id_token).await
    }

    pub async fn prune_sessions(&self) -> Result<usize> {
        self.sessions.prune_expired_sessions(Utc::now()).await
    }
}

/// Makes a return path safe to redirect to: only a local absolute path is
/// accepted. Anything else falls back to `/`.
pub fn sanitize_return_to(value: &str) -> String {
    let value = value.trim();
    if value.is_empty()
        || !value.starts_with('/')
        || value.starts_with("//")
        || value.starts_with("/\\")
        || value.chars().any(char::is_control)
    {
        return "/".to_string();
    }
    value.to_string()
}

/// Extracts one cookie value from a `Cookie` header.
pub fn cookie_value<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').find_map(|part| {
        let (key, value) = part.trim().split_once('=')?;
        (key == name).then_some(value.trim())
    })
}

/// 64 hex characters from two independent v4 UUIDs.
pub fn random_session_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

pub fn hash_session_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (left, right) in left.iter().zip(right) {
        diff |= left ^ right;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MemorySessions {
        sessions: Mutex<HashMap<String, Session>>,
        reads: AtomicUsize,
    }

    impl MemorySessions {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                sessions: Mutex::new(HashMap::new()),
                reads: AtomicUsize::new(0),
            })
        }

        fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
            self.sessions
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
        }
    }

    #[async_trait]
    impl SessionStore for MemorySessions {
        async fn insert_session(&self, session: Session) -> Result<()> {
            self.lock().insert(session.token_hash.clone(), session);
            Ok(())
        }

        async fn get_session(&self, token_hash: &str) -> Result<Option<Session>> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            Ok(self.lock().get(token_hash).cloned())
        }

        async fn delete_session(&self, token_hash: &str) -> Result<()> {
            self.lock().remove(token_hash);
            Ok(())
        }

        async fn prune_expired_sessions(&self, now: DateTime<Utc>) -> Result<usize> {
            let mut sessions = self.lock();
            let before = sessions.len();
            sessions.retain(|_, session| !session.is_expired(now));
            Ok(before - sessions.len())
        }
    }

    struct ScriptedProvider {
        begins: AtomicUsize,
    }

    impl ScriptedProvider {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                begins: AtomicUsize::new(0),
            })
        }
    }

    #[async_trait]
    impl AuthProvider for ScriptedProvider {
        fn name(&self) -> &'static str {
            "scripted"
        }

        async fn begin(&self) -> Result<AuthorizationStart> {
            let index = self.begins.fetch_add(1, Ordering::SeqCst) + 1;
            Ok(AuthorizationStart {
                url: format!("https://idp.example/authorize?state=s{index}"),
                state: format!("s{index}"),
                nonce: format!("n{index}"),
                code_verifier: format!("v{index}"),
            })
        }

        async fn complete(&self, code: &str, pending: &PendingLogin) -> Result<CompletedLogin> {
            if code == "bad-code" {
                return Err(Error::Auth("provider rejected the code".into()));
            }
            if pending.nonce != "n1" {
                return Err(Error::Auth("nonce mismatch".into()));
            }
            Ok(CompletedLogin {
                identity: Identity {
                    subject: "user-1".into(),
                    username: "alice".into(),
                    email: Some("alice@example.test".into()),
                    display_name: Some("Alice".into()),
                    groups: vec!["admins".into()],
                },
                id_token: Some("id-token".into()),
            })
        }

        async fn logout_url(&self, id_token: Option<&str>) -> Option<String> {
            Some(format!(
                "https://idp.example/logout?hint={}",
                id_token.unwrap_or("none")
            ))
        }
    }

    struct Recorder {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl Authenticator for Recorder {
        fn name(&self) -> &'static str {
            "recorder"
        }

        async fn authenticate(
            &self,
            _credentials: &RequestCredentials,
        ) -> Result<Option<Identity>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(None)
        }
    }

    fn service_with(
        provider: Arc<ScriptedProvider>,
        sessions: Arc<MemorySessions>,
        extra: Vec<Arc<dyn Authenticator>>,
    ) -> AuthService {
        AuthService::new(provider, sessions, extra, Duration::from_secs(3600), true)
    }

    #[tokio::test]
    async fn login_creates_a_session_and_consumes_state() {
        let provider = ScriptedProvider::new();
        let sessions = MemorySessions::new();
        let service = service_with(provider.clone(), sessions.clone(), Vec::new());
        let url = service.begin_login("/api/projects").await.unwrap();
        assert!(url.starts_with("https://idp.example/authorize"));
        assert_eq!(service.pending_len(), 1);

        let completion = service.complete_login("good-code", "s1").await.unwrap();
        assert_eq!(completion.identity.username, "alice");
        assert_eq!(completion.return_to, "/api/projects");
        assert_eq!(completion.token.len(), 64);
        assert_eq!(service.pending_len(), 0);
        assert!(sessions
            .lock()
            .contains_key(&hash_session_token(&completion.token)));

        let replay = service.complete_login("good-code", "s1").await;
        assert!(replay.is_err());
    }

    #[tokio::test]
    async fn expired_state_is_rejected() {
        let provider = ScriptedProvider::new();
        let sessions = MemorySessions::new();
        let service =
            service_with(provider, sessions, Vec::new()).with_login_ttl(Duration::from_millis(1));
        service.begin_login("/").await.unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
        let err = service.complete_login("good-code", "s1").await.unwrap_err();
        assert!(err.to_string().contains("expired"));
    }

    #[tokio::test]
    async fn provider_error_creates_no_session() {
        let provider = ScriptedProvider::new();
        let sessions = MemorySessions::new();
        let service = service_with(provider, sessions.clone(), Vec::new());
        service.begin_login("/").await.unwrap();
        let err = service.complete_login("bad-code", "s1").await.unwrap_err();
        assert!(err.to_string().contains("rejected"));
        assert!(sessions.lock().is_empty());
    }

    #[tokio::test]
    async fn logout_deletes_the_session_and_returns_the_id_token() {
        let provider = ScriptedProvider::new();
        let sessions = MemorySessions::new();
        let service = service_with(provider, sessions.clone(), Vec::new());
        service.begin_login("/").await.unwrap();
        let completion = service.complete_login("good-code", "s1").await.unwrap();
        let hint = service.logout(&completion.token).await.unwrap();
        assert_eq!(hint.as_deref(), Some("id-token"));
        assert!(sessions.lock().is_empty());
    }

    #[tokio::test]
    async fn bearer_wins_before_session_and_stops_the_chain() {
        let provider = ScriptedProvider::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let bearer = Arc::new(BearerAuthenticator::new(vec![ApiToken::new(
            "ci", "secret",
        )]));
        let recorder = Arc::new(Recorder {
            calls: Arc::clone(&calls),
        });
        let service = service_with(provider, MemorySessions::new(), vec![bearer, recorder]);
        let identity = service
            .authenticate(&RequestCredentials {
                authorization: Some("Bearer secret".into()),
                cookie: None,
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(identity.subject, "api:ci");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn invalid_bearer_falls_through_and_unknown_credentials_fail() {
        let provider = ScriptedProvider::new();
        let service = service_with(provider, MemorySessions::new(), Vec::new());
        let identity = service
            .authenticate(&RequestCredentials {
                authorization: Some("Bearer wrong".into()),
                cookie: None,
            })
            .await
            .unwrap();
        assert!(identity.is_none());

        let identity = service
            .authenticate(&RequestCredentials {
                authorization: Some("Basic nope".into()),
                cookie: Some("other=1".into()),
            })
            .await
            .unwrap();
        assert!(identity.is_none());
    }

    #[tokio::test]
    async fn expired_session_is_deleted() {
        let sessions = MemorySessions::new();
        let now = Utc::now();
        sessions
            .insert_session(Session {
                token_hash: hash_session_token("expired"),
                identity: Identity::api("old"),
                id_token: None,
                created_at: now - ChronoDuration::hours(2),
                expires_at: now - ChronoDuration::hours(1),
            })
            .await
            .unwrap();
        let authenticator = SessionAuthenticator::new(sessions.clone());
        let identity = authenticator
            .authenticate(&RequestCredentials {
                authorization: None,
                cookie: Some(format!("{SESSION_COOKIE}=expired")),
            })
            .await
            .unwrap();
        assert!(identity.is_none());
        assert!(sessions.lock().is_empty());
    }

    #[tokio::test]
    async fn session_cookie_authenticates() {
        let sessions = MemorySessions::new();
        let now = Utc::now();
        sessions
            .insert_session(Session {
                token_hash: hash_session_token("valid"),
                identity: Identity {
                    subject: "sub".into(),
                    username: "alice".into(),
                    email: None,
                    display_name: None,
                    groups: Vec::new(),
                },
                id_token: None,
                created_at: now,
                expires_at: now + ChronoDuration::hours(1),
            })
            .await
            .unwrap();
        let authenticator = SessionAuthenticator::new(sessions);
        let identity = authenticator
            .authenticate(&RequestCredentials {
                authorization: None,
                cookie: Some(format!("a=1; {SESSION_COOKIE}=valid; b=2")),
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(identity.username, "alice");
    }

    #[test]
    fn return_paths_are_local_only() {
        assert_eq!(sanitize_return_to("/api/projects"), "/api/projects");
        assert_eq!(sanitize_return_to("  /apps/x/ "), "/apps/x/");
        for bad in [
            "",
            "https://evil.example",
            "//evil.example",
            "/\\evil.example",
            "/ok\nLocation: https://evil.example",
        ] {
            assert_eq!(sanitize_return_to(bad), "/", "{bad:?}");
        }
    }

    #[test]
    fn api_token_debug_redacts_the_value() {
        let token = ApiToken::new("ci", "super-secret");
        let rendered = format!("{token:?}");
        assert!(!rendered.contains("super-secret"));
        assert!(rendered.contains("<redacted>"));
    }

    #[test]
    fn cookie_value_finds_the_named_cookie() {
        assert_eq!(
            cookie_value("a=1; workbench_session=xyz", SESSION_COOKIE),
            Some("xyz")
        );
        assert_eq!(
            cookie_value("workbench_session=xyz; a=1", SESSION_COOKIE),
            Some("xyz")
        );
        assert_eq!(cookie_value("a=1", SESSION_COOKIE), None);
    }

    #[test]
    fn session_tokens_are_random_and_hashed() {
        let first = random_session_token();
        let second = random_session_token();
        assert_eq!(first.len(), 64);
        assert_ne!(first, second);
        assert_ne!(hash_session_token(&first), first);
        assert_eq!(hash_session_token(&first).len(), 64);
    }
}
