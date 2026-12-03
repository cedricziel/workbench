use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use openidconnect::core::{CoreClient, CoreIdToken};
use openidconnect::reqwest::Client as HttpClient;
use openidconnect::{
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, LogoutRequest, Nonce,
    PkceCodeChallenge, PkceCodeVerifier, PostLogoutRedirectUrl, ProviderMetadataWithLogout,
    RedirectUrl, Scope, TokenResponse,
};
use std::sync::RwLock;
use std::time::{Duration, Instant};
use workbench_core::{
    AuthProvider, AuthorizationStart, CompletedLogin, Error, Identity, OidcConfig, PendingLogin,
    Result,
};

const METADATA_TTL: Duration = Duration::from_secs(300);

struct CachedMetadata {
    metadata: ProviderMetadataWithLogout,
    fetched_at: Instant,
}

/// OIDC provider backed by discovery, PKCE S256, and verified ID tokens. The
/// issuer is the per-client issuer URL Kanidm publishes, for example
/// `https://idm.example.com/oauth2/openid/workbench`.
pub struct OidcProvider {
    issuer: IssuerUrl,
    client_id: ClientId,
    client_secret: ClientSecret,
    redirect_url: RedirectUrl,
    post_logout_redirect_url: Option<String>,
    scopes: Vec<String>,
    http: HttpClient,
    cache: RwLock<Option<CachedMetadata>>,
}

impl OidcProvider {
    pub fn new(config: &OidcConfig) -> Result<Self> {
        crate::crypto::install_provider();
        let issuer = IssuerUrl::new(config.issuer().to_string())
            .map_err(|err| Error::Config(format!("invalid OIDC issuer: {err}")))?;
        let redirect_url = RedirectUrl::new(config.redirect_url().to_string())
            .map_err(|err| Error::Config(format!("invalid OIDC redirect URL: {err}")))?;
        let http = HttpClient::builder()
            .redirect(openidconnect::reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|err| Error::Config(format!("failed to build the OIDC HTTP client: {err}")))?;
        Ok(Self {
            issuer,
            client_id: ClientId::new(config.client_id().to_string()),
            client_secret: ClientSecret::new(config.client_secret().to_string()),
            redirect_url,
            post_logout_redirect_url: config.post_logout_redirect_url().map(str::to_string),
            scopes: config.scopes().to_vec(),
            http,
            cache: RwLock::new(None),
        })
    }

    async fn discover(&self) -> Result<ProviderMetadataWithLogout> {
        ProviderMetadataWithLogout::discover_async(self.issuer.clone(), &self.http)
            .await
            .map_err(|err| Error::Auth(format!("OIDC discovery failed: {err}")))
    }

    fn cached(&self) -> Option<ProviderMetadataWithLogout> {
        let cache = self
            .cache
            .read()
            .unwrap_or_else(|poison| poison.into_inner());
        cache
            .as_ref()
            .filter(|cached| cached.fetched_at.elapsed() < METADATA_TTL)
            .map(|cached| cached.metadata.clone())
    }

    fn store(&self, metadata: &ProviderMetadataWithLogout) {
        let mut cache = self
            .cache
            .write()
            .unwrap_or_else(|poison| poison.into_inner());
        *cache = Some(CachedMetadata {
            metadata: metadata.clone(),
            fetched_at: Instant::now(),
        });
    }

    async fn metadata(&self) -> Result<ProviderMetadataWithLogout> {
        if let Some(metadata) = self.cached() {
            return Ok(metadata);
        }
        let metadata = self.discover().await?;
        self.store(&metadata);
        Ok(metadata)
    }

    /// Callback exchanges always rediscover so a rotated signing key cannot
    /// reject a valid token until the cache expires.
    async fn fresh_metadata(&self) -> Result<ProviderMetadataWithLogout> {
        let metadata = self.discover().await?;
        self.store(&metadata);
        Ok(metadata)
    }
}

#[async_trait]
impl AuthProvider for OidcProvider {
    fn name(&self) -> &'static str {
        "oidc"
    }

    fn issuer(&self) -> Option<&str> {
        Some(self.issuer.as_str())
    }

    async fn begin(&self) -> Result<AuthorizationStart> {
        let metadata = self.metadata().await?;
        let client = CoreClient::from_provider_metadata(
            metadata,
            self.client_id.clone(),
            Some(self.client_secret.clone()),
        )
        .set_redirect_uri(self.redirect_url.clone());
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let mut request = client.authorize_url(
            openidconnect::core::CoreAuthenticationFlow::AuthorizationCode,
            CsrfToken::new_random,
            Nonce::new_random,
        );
        for scope in &self.scopes {
            if scope != "openid" {
                request = request.add_scope(Scope::new(scope.clone()));
            }
        }
        let (url, state, nonce) = request.set_pkce_challenge(challenge).url();
        Ok(AuthorizationStart {
            url: url.to_string(),
            state: state.secret().clone(),
            nonce: nonce.secret().clone(),
            code_verifier: verifier.secret().clone(),
        })
    }

    async fn complete(&self, code: &str, pending: &PendingLogin) -> Result<CompletedLogin> {
        let metadata = self.fresh_metadata().await?;
        let client = CoreClient::from_provider_metadata(
            metadata,
            self.client_id.clone(),
            Some(self.client_secret.clone()),
        )
        .set_redirect_uri(self.redirect_url.clone());
        let token_response = client
            .exchange_code(AuthorizationCode::new(code.to_string()))
            .map_err(|err| Error::Auth(format!("OIDC code exchange failed: {err}")))?
            .set_pkce_verifier(PkceCodeVerifier::new(pending.code_verifier.clone()))
            .request_async(&self.http)
            .await
            .map_err(|err| Error::Auth(format!("OIDC code exchange failed: {err}")))?;

        let id_token = token_response
            .id_token()
            .ok_or_else(|| Error::Auth("OIDC provider returned no ID token".into()))?;
        let claims = id_token
            .claims(
                &client.id_token_verifier(),
                &Nonce::new(pending.nonce.clone()),
            )
            .map_err(|err| Error::Auth(format!("OIDC ID token rejected: {err}")))?;

        let subject = claims.subject().as_str().to_string();
        let email = claims.email().map(|email| email.as_str().to_string());
        let username = claims
            .preferred_username()
            .map(|username| username.as_str().to_string())
            .or_else(|| email.clone())
            .unwrap_or_else(|| subject.clone());
        let display_name = claims
            .name()
            .and_then(|name| name.get(None))
            .map(|name| name.as_str().to_string());
        let raw = id_token.to_string();

        Ok(CompletedLogin {
            identity: Identity {
                subject,
                username,
                email,
                display_name,
                groups: groups_from_id_token(&raw),
            },
            id_token: Some(raw),
        })
    }

    async fn logout_url(&self, id_token: Option<&str>) -> Option<String> {
        let metadata = self.metadata().await.ok()?;
        let endpoint = metadata
            .additional_metadata()
            .end_session_endpoint
            .clone()?;
        let mut request = LogoutRequest::from(endpoint);
        if let Some(raw) = id_token {
            if let Ok(token) = raw.parse::<CoreIdToken>() {
                request = request.set_id_token_hint(&token);
            }
        }
        if let Some(redirect) = &self.post_logout_redirect_url {
            if let Ok(redirect) = PostLogoutRedirectUrl::new(redirect.clone()) {
                request = request.set_post_logout_redirect_uri(redirect);
            }
        }
        request = request.set_client_id(self.client_id.clone());
        Some(request.http_get_url().to_string())
    }
}

/// Reads custom claims such as `groups` from the verified token payload. The
/// signature has already been checked, so a second decode is safe.
fn groups_from_id_token(token: &str) -> Vec<String> {
    let Some(payload) = token.split('.').nth(1) else {
        return Vec::new();
    };
    let Ok(bytes) = URL_SAFE_NO_PAD.decode(payload) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Vec::new();
    };
    value
        .get("groups")
        .and_then(|groups| groups.as_array())
        .map(|groups| {
            groups
                .iter()
                .filter_map(|group| group.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Form, State};
    use axum::http::HeaderMap;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use chrono::Utc;
    use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    const PRIVATE_KEY: &str = "-----BEGIN PRIVATE KEY-----
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgH3VH8hu80GOgxdU9
6de0QbXGrc/CieH8PBTuis4Rxn6hRANCAARJy84ENUxh+r8+P9ZqIVwJ/rHeTkte
1m65MppzEQvs7wiovquChMbXmet7ckpQiEpH322luPScIWKMME2F8Xuu
-----END PRIVATE KEY-----";

    const JWK_X: &str = "ScvOBDVMYfq_Pj_WaiFcCf6x3k5LXtZuuTKacxEL7O8";
    const JWK_Y: &str = "CKi-q4KExteZ63tySlCISkffbaW49JwhYowwTYXxe64";
    const KID: &str = "test-key";

    #[derive(Default)]
    struct MockState {
        base: String,
        nonce: String,
        include_logout: bool,
        wrong_nonce: bool,
        wrong_audience: bool,
        expired: bool,
        tamper: bool,
        form: Option<HashMap<String, String>>,
        authorization: Option<String>,
    }

    impl MockState {
        fn new(include_logout: bool) -> Arc<Mutex<Self>> {
            Arc::new(Mutex::new(Self {
                nonce: String::new(),
                include_logout,
                ..Self::default()
            }))
        }
    }

    async fn spawn_mock(state: Arc<Mutex<MockState>>) -> String {
        let app = Router::new()
            .route(
                "/oauth2/openid/workbench/.well-known/openid-configuration",
                get(discovery),
            )
            .route("/jwks", get(jwks))
            .route("/token", post(token))
            .with_state(state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        state.lock().unwrap().base = base.clone();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        base
    }

    async fn discovery(State(state): State<Arc<Mutex<MockState>>>) -> Json<Value> {
        let state = state.lock().unwrap();
        let mut value = json!({
            "issuer": format!("{}/oauth2/openid/workbench", state.base),
            "authorization_endpoint": format!("{}/authorize", state.base),
            "token_endpoint": format!("{}/token", state.base),
            "jwks_uri": format!("{}/jwks", state.base),
            "response_types_supported": ["code"],
            "subject_types_supported": ["public"],
            "id_token_signing_alg_values_supported": ["ES256"],
            "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post"],
            "scopes_supported": ["openid", "profile", "email", "groups"]
        });
        if state.include_logout {
            value["end_session_endpoint"] = json!(format!("{}/logout", state.base));
        }
        Json(value)
    }

    async fn jwks() -> Json<Value> {
        Json(json!({
            "keys": [{
                "kty": "EC",
                "crv": "P-256",
                "x": JWK_X,
                "y": JWK_Y,
                "kid": KID,
                "use": "sig",
                "alg": "ES256"
            }]
        }))
    }

    async fn token(
        State(state): State<Arc<Mutex<MockState>>>,
        headers: HeaderMap,
        Form(form): Form<HashMap<String, String>>,
    ) -> Json<Value> {
        let mut state = state.lock().unwrap();
        state.form = Some(form.clone());
        state.authorization = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);

        let now = Utc::now().timestamp();
        let nonce = if state.wrong_nonce {
            "wrong-nonce".to_string()
        } else {
            state.nonce.clone()
        };
        let audience = if state.wrong_audience {
            "other-client"
        } else {
            "workbench"
        };
        let exp = if state.expired { now - 60 } else { now + 3600 };
        let claims = json!({
            "iss": format!("{}/oauth2/openid/workbench", state.base),
            "sub": "user-1",
            "aud": audience,
            "exp": exp,
            "iat": now,
            "nonce": nonce,
            "preferred_username": "alice",
            "email": "alice@example.test",
            "name": "Alice",
            "groups": ["admins", "builders"]
        });

        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some(KID.to_string());
        let key = EncodingKey::from_ec_pem(PRIVATE_KEY.as_bytes()).unwrap();
        let mut signed = encode(&header, &claims, &key).unwrap();
        if state.tamper {
            let mut parts: Vec<String> = signed.split('.').map(str::to_string).collect();
            let signature = parts.last_mut().unwrap();
            let first = if signature.starts_with('A') { "B" } else { "A" };
            signature.replace_range(..1, first);
            signed = parts.join(".");
        }

        Json(json!({
            "access_token": "access-token",
            "token_type": "Bearer",
            "expires_in": 3600,
            "id_token": signed
        }))
    }

    fn config(base: &str) -> OidcConfig {
        OidcConfig::new(
            format!("{base}/oauth2/openid/workbench"),
            "workbench",
            "client-secret",
            format!("{base}/auth/callback"),
            Some(format!("{base}/")),
            vec![
                "openid".into(),
                "profile".into(),
                "email".into(),
                "groups".into(),
            ],
        )
    }

    async fn start(include_logout: bool) -> (Arc<Mutex<MockState>>, OidcProvider, String) {
        let state = MockState::new(include_logout);
        let base = spawn_mock(state.clone()).await;
        let provider = OidcProvider::new(&config(&base)).unwrap();
        (state, provider, base)
    }

    fn pending(start: &AuthorizationStart) -> PendingLogin {
        PendingLogin {
            nonce: start.nonce.clone(),
            code_verifier: start.code_verifier.clone(),
            return_to: "/".into(),
            created_at: Utc::now(),
        }
    }

    #[tokio::test]
    async fn begin_uses_discovery_and_pkce() {
        let (_state, provider, _base) = start(true).await;
        let begin = provider.begin().await.unwrap();
        let url = url::Url::parse(&begin.url).unwrap();
        let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(url.path(), "/authorize");
        assert_eq!(query.get("response_type").map(String::as_str), Some("code"));
        assert_eq!(
            query.get("client_id").map(String::as_str),
            Some("workbench")
        );
        let expected_redirect = format!("{_base}/auth/callback");
        assert_eq!(
            query.get("redirect_uri").map(String::as_str),
            Some(expected_redirect.as_str())
        );
        assert!(query.get("state").is_some_and(|value| !value.is_empty()));
        assert!(query.get("nonce").is_some_and(|value| !value.is_empty()));
        assert_eq!(
            query.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        assert!(query
            .get("code_challenge")
            .is_some_and(|value| !value.is_empty()));
        assert!(query
            .get("scope")
            .is_some_and(|value| value.split(' ').any(|scope| scope == "groups")));
    }

    #[tokio::test]
    async fn valid_callback_maps_claims() {
        let (state, provider, _base) = start(true).await;
        let begin = provider.begin().await.unwrap();
        state.lock().unwrap().nonce = begin.nonce.clone();
        let completed = provider
            .complete("test-code", &pending(&begin))
            .await
            .unwrap();
        assert_eq!(completed.identity.subject, "user-1");
        assert_eq!(completed.identity.username, "alice");
        assert_eq!(
            completed.identity.email.as_deref(),
            Some("alice@example.test")
        );
        assert_eq!(completed.identity.display_name.as_deref(), Some("Alice"));
        assert_eq!(completed.identity.groups, ["admins", "builders"]);
        assert!(completed.id_token.is_some());

        let state = state.lock().unwrap();
        let form = state.form.as_ref().unwrap();
        assert_eq!(form.get("code").map(String::as_str), Some("test-code"));
        assert_eq!(
            form.get("code_verifier").map(String::as_str),
            Some(begin.code_verifier.as_str())
        );
        assert!(state
            .authorization
            .as_deref()
            .is_some_and(|header| header.starts_with("Basic ")));
    }

    #[tokio::test]
    async fn invalid_nonce_is_rejected() {
        let (state, provider, _base) = start(true).await;
        let begin = provider.begin().await.unwrap();
        state.lock().unwrap().nonce = begin.nonce.clone();
        state.lock().unwrap().wrong_nonce = true;
        let err = provider
            .complete("test-code", &pending(&begin))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("ID token"), "{err}");
    }

    #[tokio::test]
    async fn wrong_audience_is_rejected() {
        let (state, provider, _base) = start(true).await;
        let begin = provider.begin().await.unwrap();
        state.lock().unwrap().nonce = begin.nonce.clone();
        state.lock().unwrap().wrong_audience = true;
        assert!(provider
            .complete("test-code", &pending(&begin))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn expired_token_is_rejected() {
        let (state, provider, _base) = start(true).await;
        let begin = provider.begin().await.unwrap();
        state.lock().unwrap().nonce = begin.nonce.clone();
        state.lock().unwrap().expired = true;
        assert!(provider
            .complete("test-code", &pending(&begin))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn tampered_signature_is_rejected() {
        let (state, provider, _base) = start(true).await;
        let begin = provider.begin().await.unwrap();
        state.lock().unwrap().nonce = begin.nonce.clone();
        state.lock().unwrap().tamper = true;
        assert!(provider
            .complete("test-code", &pending(&begin))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn logout_uses_the_discovered_endpoint() {
        let (state, provider, _base) = start(true).await;
        let begin = provider.begin().await.unwrap();
        state.lock().unwrap().nonce = begin.nonce.clone();
        let completed = provider
            .complete("test-code", &pending(&begin))
            .await
            .unwrap();
        let url = provider
            .logout_url(completed.id_token.as_deref())
            .await
            .unwrap();
        assert!(url.contains("/logout?"));
        assert!(url.contains("id_token_hint="));
        assert!(url.contains("post_logout_redirect_uri="));
    }

    #[tokio::test]
    async fn logout_is_absent_without_an_endpoint() {
        let (_state, provider, _base) = start(false).await;
        provider.begin().await.unwrap();
        assert!(provider.logout_url(Some("token")).await.is_none());
    }
}
