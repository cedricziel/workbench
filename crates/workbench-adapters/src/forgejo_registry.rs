use async_trait::async_trait;
use bytes::Bytes;
use reqwest::{header, Method, Response, StatusCode};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt;
use std::path::Path;
use url::Url;
use workbench_core::{Error, ImageReferences, OciDigest, OciImageDescriptor, Registry, Result};

const MAX_RETRIES: usize = 2;
const OCI_IMAGE_MANIFEST: &str = "application/vnd.oci.image.manifest.v1+json";
const OCI_IMAGE_INDEX: &str = "application/vnd.oci.image.index.v1+json";
const OCI_MANIFEST_ACCEPT: &str =
    "application/vnd.oci.image.manifest.v1+json, application/vnd.oci.image.index.v1+json";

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
            .connect_timeout(std::time::Duration::from_secs(10))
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
        body: Option<Bytes>,
        content_type: Option<&str>,
        accept: Option<&str>,
    ) -> Result<Response> {
        let retry_safe = matches!(
            method,
            Method::GET | Method::HEAD | Method::PUT | Method::DELETE
        );
        for attempt in 0..=MAX_RETRIES {
            let timeout = std::time::Duration::from_secs(
                30 + body
                    .as_ref()
                    .map_or(0, |bytes| bytes.len() as u64 / (1024 * 1024)),
            );
            let mut request = self
                .client
                .request(method.clone(), url.clone())
                .basic_auth(&self.config.username, Some(&self.config.token))
                .timeout(timeout);
            if let Some(bytes) = &body {
                request = request.body(bytes.clone());
            }
            if let Some(value) = content_type {
                request = request.header(header::CONTENT_TYPE, value);
            }
            if let Some(value) = accept {
                request = request.header(header::ACCEPT, value);
            }
            let response = match request.send().await {
                Ok(response) => response,
                Err(_) if retry_safe && attempt < MAX_RETRIES => continue,
                Err(_) => return Err(Error::Build("registry request failed".into())),
            };
            if (retry_safe || response.status() == StatusCode::TOO_MANY_REQUESTS)
                && retryable(response.status())
                && attempt < MAX_RETRIES
            {
                tokio::time::sleep(std::time::Duration::from_millis(100 * (attempt as u64 + 1)))
                    .await;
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

    async fn upload_blob(&self, repository: &str, digest: &OciDigest, bytes: Bytes) -> Result<()> {
        let check = self
            .request(
                Method::HEAD,
                self.repository_url(repository, &format!("blobs/{}", digest.as_str()))?,
                None,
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
                Some(Bytes::new()),
                None,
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
                None,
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
                Some(Bytes::new()),
                Some("application/octet-stream"),
                None,
            )
            .await?;
        Self::ensure_success(&finish, &[StatusCode::CREATED, StatusCode::ACCEPTED])
    }

    async fn push_manifest(
        &self,
        layout: &Path,
        repository: &str,
        digest: &OciDigest,
        depth: usize,
    ) -> Result<()> {
        if depth > 8 {
            return Err(Error::Build("OCI manifest nesting is too deep".into()));
        }
        let manifest = tokio::fs::read(Self::blob_path(layout, digest))
            .await
            .map_err(|_| Error::Build("OCI manifest is missing from the image layout".into()))?;
        Self::verify_digest(digest, &manifest)?;
        let document: Value = serde_json::from_slice(&manifest)
            .map_err(|_| Error::Build("OCI manifest is invalid".into()))?;
        if document.get("schemaVersion").and_then(Value::as_u64) != Some(2) {
            return Err(Error::Build("OCI manifest is invalid".into()));
        }
        let media_type = document
            .get("mediaType")
            .and_then(Value::as_str)
            .filter(|value| matches!(*value, OCI_IMAGE_MANIFEST | OCI_IMAGE_INDEX))
            .ok_or_else(|| Error::Build("OCI manifest media type is invalid".into()))?;

        if media_type == OCI_IMAGE_INDEX {
            let manifests = document
                .get("manifests")
                .and_then(Value::as_array)
                .ok_or_else(|| Error::Build("OCI image index is invalid".into()))?;
            for descriptor in manifests {
                let child_digest = descriptor
                    .get("digest")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::Build("OCI image index is invalid".into()))?;
                let child_digest = OciDigest::parse(child_digest.to_string())
                    .map_err(|_| Error::Build("OCI image index is invalid".into()))?;
                let child = tokio::fs::read(Self::blob_path(layout, &child_digest))
                    .await
                    .map_err(|_| {
                        Error::Build("OCI image manifest is missing from the layout".into())
                    })?;
                if descriptor.get("size").and_then(Value::as_u64) != Some(child.len() as u64) {
                    return Err(Error::Build("OCI image manifest size mismatch".into()));
                }
                Self::verify_digest(&child_digest, &child)?;
                Box::pin(self.push_manifest(layout, repository, &child_digest, depth + 1)).await?;
            }
        } else {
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
                let blob_digest = descriptor
                    .get("digest")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Error::Build("OCI manifest is invalid".into()))?;
                let blob_digest = OciDigest::parse(blob_digest.to_string())
                    .map_err(|_| Error::Build("OCI manifest is invalid".into()))?;
                let bytes = tokio::fs::read(Self::blob_path(layout, &blob_digest))
                    .await
                    .map_err(|_| {
                        Error::Build("OCI image blob is missing from the layout".into())
                    })?;
                if descriptor.get("size").and_then(Value::as_u64) != Some(bytes.len() as u64) {
                    return Err(Error::Build("OCI image blob size mismatch".into()));
                }
                Self::verify_digest(&blob_digest, &bytes)?;
                self.upload_blob(repository, &blob_digest, Bytes::from(bytes))
                    .await?;
            }
        }

        let response = self
            .request(
                Method::PUT,
                self.repository_url(repository, &format!("manifests/{}", digest.as_str()))?,
                Some(Bytes::from(manifest)),
                Some(media_type),
                Some(OCI_MANIFEST_ACCEPT),
            )
            .await?;
        Self::ensure_success(&response, &[StatusCode::CREATED, StatusCode::ACCEPTED])?;
        let returned = response
            .headers()
            .get("docker-content-digest")
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| Error::Build("registry did not confirm the image digest".into()))?;
        if returned != digest.as_str() {
            return Err(Error::Build(
                "registry returned a different image digest".into(),
            ));
        }
        Ok(())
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
        StatusCode::TOO_MANY_REQUESTS
            | StatusCode::BAD_GATEWAY
            | StatusCode::SERVICE_UNAVAILABLE
            | StatusCode::GATEWAY_TIMEOUT
    ) || status.is_server_error()
}

#[async_trait]
impl Registry for ForgejoRegistry {
    fn name(&self) -> &'static str {
        "forgejo-registry"
    }

    async fn push(&self, layout: &Path, image: &OciImageDescriptor) -> Result<()> {
        self.push_manifest(layout, &image.repository, &image.digest, 0)
            .await
    }

    async fn lookup(&self, repository: &str, digest: &OciDigest) -> Result<bool> {
        let response = self
            .request(
                Method::HEAD,
                self.repository_url(repository, &format!("manifests/{}", digest.as_str()))?,
                None,
                None,
                Some(OCI_MANIFEST_ACCEPT),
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
                Some(OCI_MANIFEST_ACCEPT),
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
