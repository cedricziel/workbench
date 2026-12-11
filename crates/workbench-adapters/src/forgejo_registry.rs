use async_trait::async_trait;
use reqwest::{header, Method, Response, StatusCode};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt;
use std::path::Path;
use url::Url;
use workbench_core::{Error, ImageReferences, OciDigest, OciImageDescriptor, Registry, Result};

const MAX_RETRIES: usize = 2;

#[derive(Clone)]
/// Forgejo registry endpoint and control-plane credentials.
pub struct ForgejoRegistryConfig {
    endpoint: Url,
    username: String,
    token: String,
}

impl ForgejoRegistryConfig {
    /// Validates an HTTP(S) endpoint and non-empty registry credentials.
    pub fn new(
        endpoint: impl AsRef<str>,
        username: impl Into<String>,
        token: impl Into<String>,
    ) -> Result<Self> {
        let endpoint = Url::parse(endpoint.as_ref())
            .map_err(|_| Error::InvalidRequest("invalid registry endpoint".into()))?;
        let username = username.into();
        let token = token.into();
        if !matches!(endpoint.scheme(), "http" | "https")
            || endpoint.host_str().is_none()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
            || username.is_empty()
            || token.is_empty()
        {
            return Err(Error::InvalidRequest(
                "registry endpoint and credentials are invalid".into(),
            ));
        }
        Ok(Self {
            endpoint,
            username,
            token,
        })
    }
}

impl fmt::Debug for ForgejoRegistryConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForgejoRegistryConfig")
            .field("endpoint", &self.endpoint)
            .field("username", &self.username)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// OCI Distribution client for a Forgejo registry.
pub struct ForgejoRegistry {
    client: reqwest::Client,
    config: ForgejoRegistryConfig,
}

impl ForgejoRegistry {
    /// Creates a client with bounded request timeouts and sanitized errors.
    pub fn new(config: ForgejoRegistryConfig) -> Result<Self> {
        crate::crypto::install_provider();
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|_| Error::Build("registry client configuration failed".into()))?;
        Ok(Self { client, config })
    }

    fn repository_url(&self, repository: &str, suffix: &str) -> Result<Url> {
        let valid = !repository.is_empty()
            && !repository.starts_with('/')
            && !repository.ends_with('/')
            && repository.split('/').all(|segment| {
                !segment.is_empty()
                    && segment != "."
                    && segment != ".."
                    && segment.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(&byte)
                    })
            });
        if !valid {
            return Err(Error::InvalidRequest("invalid OCI repository name".into()));
        }
        let mut url = self.config.endpoint.clone();
        let base = url.path().trim_end_matches('/');
        url.set_path(&format!("{base}/v2/{repository}/{suffix}"));
        Ok(url)
    }

    fn blob_path(layout: &Path, digest: &OciDigest) -> std::path::PathBuf {
        let hex = digest.as_str().strip_prefix("sha256:").unwrap_or_default();
        layout.join("blobs").join("sha256").join(hex)
    }

    async fn request(
        &self,
        method: Method,
        url: Url,
        body: Option<Vec<u8>>,
        content_type: Option<&str>,
    ) -> Result<Response> {
        let retry_safe = matches!(
            method,
            Method::GET | Method::HEAD | Method::PUT | Method::DELETE
        );
        for attempt in 0..=MAX_RETRIES {
            let mut request = self
                .client
                .request(method.clone(), url.clone())
                .basic_auth(&self.config.username, Some(&self.config.token));
            if let Some(bytes) = &body {
                request = request.body(bytes.clone());
            }
            if let Some(value) = content_type {
                request = request.header(header::CONTENT_TYPE, value);
            }
            let response = match request.send().await {
                Ok(response) => response,
                Err(_) if retry_safe && attempt < MAX_RETRIES => continue,
                Err(_) => return Err(Error::Build("registry request failed".into())),
            };
            if retry_safe && retryable(response.status()) && attempt < MAX_RETRIES {
                continue;
            }
            return Ok(response);
        }
        Err(Error::Build("registry request failed".into()))
    }

    fn ensure_success(response: &Response, accepted: &[StatusCode]) -> Result<()> {
        if accepted.contains(&response.status()) {
            return Ok(());
        }
        let status = response.status();
        let message = if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            "registry authentication rejected"
        } else {
            "registry request failed"
        };
        Err(Error::Build(format!("{message} ({})", status.as_u16())))
    }

    async fn upload_blob(
        &self,
        repository: &str,
        digest: &OciDigest,
        bytes: Vec<u8>,
    ) -> Result<()> {
        let check = self
            .request(
                Method::HEAD,
                self.repository_url(repository, &format!("blobs/{}", digest.as_str()))?,
                None,
                None,
            )
            .await?;
        if check.status() == StatusCode::OK {
            return Ok(());
        }
        if check.status() != StatusCode::NOT_FOUND {
            Self::ensure_success(&check, &[StatusCode::NOT_FOUND])?;
        }

        let start = self
            .request(
                Method::POST,
                self.repository_url(repository, "blobs/uploads/")?,
                Some(Vec::new()),
                None,
            )
            .await?;
        Self::ensure_success(&start, &[StatusCode::ACCEPTED])?;
        let location = start
            .headers()
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| Error::Build("registry upload response is invalid".into()))?;
        let mut upload_url = self
            .config
            .endpoint
            .join(location)
            .map_err(|_| Error::Build("registry upload response is invalid".into()))?;
        if upload_url.origin() != self.config.endpoint.origin() {
            return Err(Error::Build("registry upload response is invalid".into()));
        }
        let patch = self
            .request(
                Method::PATCH,
                upload_url.clone(),
                Some(bytes.clone()),
                Some("application/octet-stream"),
            )
            .await?;
        Self::ensure_success(&patch, &[StatusCode::ACCEPTED])?;
        if let Some(location) = patch
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
        {
            upload_url = self
                .config
                .endpoint
                .join(location)
                .map_err(|_| Error::Build("registry upload response is invalid".into()))?;
        }
        if upload_url.origin() != self.config.endpoint.origin() {
            return Err(Error::Build("registry upload response is invalid".into()));
        }
        upload_url
            .query_pairs_mut()
            .append_pair("digest", digest.as_str());
        let finish = self
            .request(
                Method::PUT,
                upload_url,
                Some(Vec::new()),
                Some("application/octet-stream"),
            )
            .await?;
        Self::ensure_success(&finish, &[StatusCode::CREATED, StatusCode::ACCEPTED])
    }

    fn verify_digest(digest: &OciDigest, bytes: &[u8]) -> Result<()> {
        let hex = Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let calculated = format!("sha256:{hex}");
        if calculated != digest.as_str() {
            return Err(Error::Build("OCI content digest mismatch".into()));
        }
        Ok(())
    }
}

fn retryable(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT
    ) || status.is_server_error()
}

#[async_trait]
impl Registry for ForgejoRegistry {
    fn name(&self) -> &'static str {
        "forgejo-registry"
    }

    async fn push(&self, layout: &Path, image: &OciImageDescriptor) -> Result<()> {
        let manifest_path = Self::blob_path(layout, &image.digest);
        let manifest = tokio::fs::read(&manifest_path)
            .await
            .map_err(|_| Error::Build("OCI manifest is missing from the image layout".into()))?;
        Self::verify_digest(&image.digest, &manifest)?;
        let document: Value = serde_json::from_slice(&manifest)
            .map_err(|_| Error::Build("OCI manifest is invalid".into()))?;
        if document.get("schemaVersion").and_then(Value::as_u64) != Some(2) {
            return Err(Error::Build("OCI manifest is invalid".into()));
        }
        let config = document
            .get("config")
            .ok_or_else(|| Error::Build("OCI manifest is invalid".into()))?;
        let layers = document
            .get("layers")
            .and_then(Value::as_array)
            .ok_or_else(|| Error::Build("OCI manifest is invalid".into()))?;
        let mut descriptors = vec![config];
        descriptors.extend(layers.iter());
        for descriptor in descriptors {
            let digest = descriptor
                .get("digest")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::Build("OCI manifest is invalid".into()))?;
            let digest = OciDigest::parse(digest.to_string())
                .map_err(|_| Error::Build("OCI manifest is invalid".into()))?;
            let bytes = tokio::fs::read(Self::blob_path(layout, &digest))
                .await
                .map_err(|_| Error::Build("OCI image blob is missing from the layout".into()))?;
            if descriptor.get("size").and_then(Value::as_u64) != Some(bytes.len() as u64) {
                return Err(Error::Build("OCI image blob size mismatch".into()));
            }
            Self::verify_digest(&digest, &bytes)?;
            self.upload_blob(&image.repository, &digest, bytes).await?;
        }
        let response = self
            .request(
                Method::PUT,
                self.repository_url(
                    &image.repository,
                    &format!("manifests/{}", image.digest.as_str()),
                )?,
                Some(manifest),
                Some("application/vnd.oci.image.manifest.v1+json"),
            )
            .await?;
        Self::ensure_success(&response, &[StatusCode::CREATED, StatusCode::ACCEPTED])?;
        let returned = response
            .headers()
            .get("docker-content-digest")
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| Error::Build("registry did not confirm the image digest".into()))?;
        if returned != image.digest.as_str() {
            return Err(Error::Build(
                "registry returned a different image digest".into(),
            ));
        }
        Ok(())
    }

    async fn lookup(&self, repository: &str, digest: &OciDigest) -> Result<bool> {
        let response = self
            .request(
                Method::HEAD,
                self.repository_url(repository, &format!("manifests/{}", digest.as_str()))?,
                None,
                None,
            )
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(false);
        }
        Self::ensure_success(&response, &[StatusCode::OK])?;
        if let Some(returned) = response.headers().get("docker-content-digest") {
            if returned.to_str().unwrap_or_default() != digest.as_str() {
                return Err(Error::Build(
                    "registry returned a different image digest".into(),
                ));
            }
        }
        Ok(true)
    }

    async fn delete(
        &self,
        repository: &str,
        digest: &OciDigest,
        references: ImageReferences,
    ) -> Result<bool> {
        if !references.may_delete() {
            return Ok(false);
        }
        let response = self
            .request(
                Method::DELETE,
                self.repository_url(repository, &format!("manifests/{}", digest.as_str()))?,
                None,
                None,
            )
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(false);
        }
        Self::ensure_success(&response, &[StatusCode::ACCEPTED, StatusCode::OK])?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode as AxumStatus;
    use axum::routing::any;
    use axum::Router;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn auth_rejection_does_not_expose_credentials_or_response_body() {
        let app = Router::new().fallback(any(|| async {
            (AxumStatus::UNAUTHORIZED, "secret-token control-plane")
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let endpoint = format!("http://{address}");
        let config =
            ForgejoRegistryConfig::new(&endpoint, "control-plane", "secret-token").unwrap();
        assert!(!format!("{config:?}").contains("secret-token"));
        let digest = OciDigest::parse(format!("sha256:{}", "a".repeat(64))).unwrap();
        let error = ForgejoRegistry::new(config)
            .unwrap()
            .lookup("team/app", &digest)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("401"));
        assert!(!error.contains("secret-token"));
        assert!(!error.contains("control-plane"));
        server.abort();
    }
}
