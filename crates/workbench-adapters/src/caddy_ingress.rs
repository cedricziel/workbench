use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use std::{net::SocketAddr, time::Duration};
use tokio::sync::OnceCell;
use workbench_core::{Error, Hostname, Ingress, IngressRoute, Result};

pub const APPS_BASE_DOMAIN_ENV: &str = "WORKBENCH_APPS_BASE_DOMAIN";
pub const CADDY_ROUTES_PATH_ENV: &str = "WORKBENCH_CADDY_ROUTES_PATH";
pub const APPS_PROXY_ADDRESS_ENV: &str = "WORKBENCH_APPS_PROXY_ADDRESS";
const DEFAULT_CADDY_ROUTES_PATH: &str = "/config/apps/http/servers/srv0/routes";
const TLS_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct CaddyIngress {
    client: Client,
    admin_url: String,
    routes_path: String,
    base_domain: Hostname,
    proxy_address: SocketAddr,
    routes_path_checked: std::sync::Arc<OnceCell<()>>,
}

impl CaddyIngress {
    pub fn new(
        admin_url: impl Into<String>,
        routes_path: impl Into<String>,
        base_domain: impl Into<String>,
        proxy_address: SocketAddr,
    ) -> Result<Self> {
        crate::crypto::install_provider();
        let admin_url = admin_url.into().trim_end_matches('/').to_string();
        let url = url::Url::parse(&admin_url)
            .map_err(|_| Error::Config("Caddy admin URL must be an HTTP URL".into()))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(Error::Config("Caddy admin URL must be an HTTP URL".into()));
        }
        let routes_path = validate_routes_path(&routes_path.into())?;
        let base_domain = validate_domain(&base_domain.into())?;
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| Error::Config("could not create Caddy admin client".into()))?;
        Ok(Self {
            client,
            admin_url,
            routes_path,
            base_domain,
            proxy_address,
            routes_path_checked: std::sync::Arc::new(OnceCell::new()),
        })
    }

    pub fn from_env(admin_url: impl Into<String>) -> Result<Self> {
        let domain = std::env::var(APPS_BASE_DOMAIN_ENV)
            .map_err(|_| Error::Config(format!("{APPS_BASE_DOMAIN_ENV} must be set")))?;
        let routes_path = std::env::var(CADDY_ROUTES_PATH_ENV)
            .unwrap_or_else(|_| DEFAULT_CADDY_ROUTES_PATH.to_string());
        let proxy_address = std::env::var(APPS_PROXY_ADDRESS_ENV)
            .map_err(|_| Error::Config(format!("{APPS_PROXY_ADDRESS_ENV} must be set")))?
            .parse::<SocketAddr>()
            .map_err(|_| {
                Error::Config(format!("{APPS_PROXY_ADDRESS_ENV} must be a socket address"))
            })?;
        Self::new(admin_url, routes_path, domain, proxy_address)
    }

    pub fn base_domain(&self) -> &str {
        self.base_domain.as_str()
    }

    async fn ensure_routes_path(&self) -> Result<()> {
        self.routes_path_checked
            .get_or_try_init(|| async {
                let response = self.request(Method::GET, &self.routes_path, None).await?;
                if !response.status().is_success() {
                    return Err(Error::Config(
                        "Caddy routes path is unavailable; check WORKBENCH_CADDY_ROUTES_PATH"
                            .into(),
                    ));
                }
                let routes: Value = response.json().await.map_err(|_| {
                    Error::Config("Caddy routes path did not return a JSON array".into())
                })?;
                if !routes.is_array() {
                    return Err(Error::Config(
                        "Caddy routes path did not return a JSON array".into(),
                    ));
                }
                Ok(())
            })
            .await
            .map(|_| ())
    }

    fn route_id(&self, hostname: &Hostname) -> String {
        format!("workbench-{hostname}")
    }

    fn route_config(&self, route: &IngressRoute, target: &str) -> Value {
        let id = self.route_id(&route.hostname);
        json!({
            "@id": id,
            "match": [{"host": [route.hostname.as_str()]}],
            "handle": [{"handler": "reverse_proxy", "upstreams": [{"dial": target}]}],
            "terminal": true
        })
    }

    fn validate_route_hostname(&self, route: &IngressRoute) -> Result<()> {
        if matches!(
            route.kind,
            workbench_core::IngressRouteKind::Production
                | workbench_core::IngressRouteKind::Preview
        ) {
            let suffix = format!(".{}", self.base_domain.as_str());
            let label = route
                .hostname
                .as_str()
                .strip_suffix(&suffix)
                .filter(|label| !label.is_empty() && !label.contains('.'));
            if label.is_none() {
                return Err(Error::Deploy(
                    "production and preview ingress hostnames must be under the configured apps base domain".into(),
                ));
            }
        }
        Ok(())
    }

    fn target(&self, target: &str) -> Result<String> {
        let parsed = url::Url::parse(target)
            .map_err(|_| Error::Deploy("invalid ingress target URL".into()))?;
        if parsed.scheme() != "http"
            || parsed.username() != ""
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
            || parsed.path() != "/"
            || parsed.host_str().is_none()
            || parsed.port_or_known_default().is_none()
        {
            return Err(Error::Deploy(
                "ingress target must be an http origin with a port".into(),
            ));
        }
        let host = parsed.host_str().expect("host checked above");
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.to_string()
        };
        Ok(format!(
            "{host}:{}",
            parsed.port_or_known_default().expect("port checked above")
        ))
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<reqwest::Response> {
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.admin_url));
        if let Some(body) = body {
            request = request.json(&body);
        }
        request.send().await.map_err(|error| {
            Error::Deploy(format!(
                "Caddy admin API request failed: {}",
                error.without_url()
            ))
        })
    }

    async fn tls_client(
        &self,
        hostname: &str,
        root_certificate: Option<reqwest::Certificate>,
    ) -> Result<Client> {
        let mut builder = Client::builder()
            .timeout(TLS_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .resolve(hostname, self.proxy_address);
        if let Some(root_certificate) = root_certificate {
            builder = builder.add_root_certificate(root_certificate);
        }
        builder
            .build()
            .map_err(|_| Error::Deploy("could not create TLS readiness client".into()))
    }

    async fn tls_probe(
        &self,
        hostname: &str,
        root_certificate: Option<reqwest::Certificate>,
    ) -> Result<bool> {
        let hostname = match Hostname::parse(hostname) {
            Ok(hostname) => hostname,
            Err(_) => return Ok(false),
        };
        let client = self.tls_client(hostname.as_str(), root_certificate).await?;
        let url = format!("https://{hostname}/");
        Ok(client.get(url).send().await.is_ok())
    }
}

#[async_trait::async_trait]
impl Ingress for CaddyIngress {
    fn name(&self) -> &'static str {
        "caddy"
    }

    async fn switch(&self, route: &IngressRoute) -> Result<Hostname> {
        self.ensure_routes_path().await?;
        self.validate_route_hostname(route)?;
        let target = self.target(&route.target)?;
        let id = self.route_id(&route.hostname);
        let config = self.route_config(route, &target);
        let id_path = format!("/id/{id}");

        let response = self
            .request(Method::PATCH, &id_path, Some(config.clone()))
            .await?;
        if response.status().is_success() {
            return Ok(route.hostname.clone());
        }
        if response.status() != StatusCode::NOT_FOUND || !unknown_id_response(response).await {
            return Err(Error::Deploy("Caddy route update failed".into()));
        }

        let response = self
            .request(
                Method::PUT,
                &format!("{}/0", self.routes_path),
                Some(config.clone()),
            )
            .await?;
        if response.status().is_success() {
            return Ok(route.hostname.clone());
        }
        if !duplicate_id_response(response).await {
            return Err(Error::Deploy("Caddy route creation failed".into()));
        }

        let response = self.request(Method::PATCH, &id_path, Some(config)).await?;
        if response.status().is_success() {
            Ok(route.hostname.clone())
        } else {
            Err(Error::Deploy(
                "Caddy route update failed after concurrent creation".into(),
            ))
        }
    }

    async fn remove(&self, route: &IngressRoute) -> Result<()> {
        self.ensure_routes_path().await?;
        let id_path = format!("/id/{}", self.route_id(&route.hostname));
        let response = self.request(Method::DELETE, &id_path, None).await?;
        if response.status().is_success() {
            return Ok(());
        }
        if response.status() == StatusCode::NOT_FOUND && unknown_id_response(response).await {
            return Ok(());
        }
        Err(Error::Deploy("Caddy route removal failed".into()))
    }

    async fn tls_ready(&self, hostname: &str) -> Result<bool> {
        self.tls_probe(hostname, None).await
    }
}

async fn unknown_id_response(response: reqwest::Response) -> bool {
    if response.status() != StatusCode::NOT_FOUND {
        return false;
    }
    response
        .text()
        .await
        .is_ok_and(|body| body.contains("unknown object ID"))
}

async fn duplicate_id_response(response: reqwest::Response) -> bool {
    let status = response.status();
    if !matches!(status, StatusCode::BAD_REQUEST | StatusCode::CONFLICT) {
        return false;
    }
    response
        .text()
        .await
        .is_ok_and(|body| body.contains("duplicate ID"))
}

fn validate_routes_path(path: &str) -> Result<String> {
    let server = path
        .strip_prefix("/config/apps/http/servers/")
        .and_then(|path| path.strip_suffix("/routes"));
    if !path.starts_with("/config/apps/http/servers/")
        || !path.ends_with("/routes")
        || server.is_none_or(|name| {
            name.is_empty()
                || name.contains('/')
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
        || path.contains("..")
        || path.contains('?')
        || path.contains('#')
        || path.contains("//")
    {
        return Err(Error::Config(
            "Caddy routes path must name a server routes array under /config/apps/http/servers"
                .into(),
        ));
    }
    Ok(path.trim_end_matches('/').to_string())
}

fn validate_domain(domain: &str) -> Result<Hostname> {
    let domain = domain
        .strip_suffix('.')
        .unwrap_or(domain)
        .to_ascii_lowercase();
    let hostname = Hostname::parse(domain)
        .map_err(|_| Error::Config(format!("{APPS_BASE_DOMAIN_ENV} must be a DNS hostname")))?;
    if !hostname.as_str().contains('.') {
        return Err(Error::Config(format!(
            "{APPS_BASE_DOMAIN_ENV} must contain at least two labels"
        )));
    }
    Ok(hostname)
}

#[cfg(test)]
mod tls_tests {
    use super::*;
    use rcgen::{BasicConstraints, Certificate, CertificateParams, IsCa, Issuer, KeyPair};
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_rustls::TlsAcceptor;

    const HOSTNAME: &str = "shop--acme.apps.example.net";

    fn new_ca() -> (Certificate, Issuer<'static, KeyPair>) {
        let mut params = CertificateParams::new(Vec::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate().unwrap();
        let certificate = params.self_signed(&key).unwrap();
        (certificate, Issuer::new(params, key))
    }

    fn signed_server_certificate(
        hostname: &str,
        issuer: &Issuer<'_, KeyPair>,
    ) -> (Vec<u8>, Vec<u8>) {
        let params = CertificateParams::new(vec![hostname.into()]).unwrap();
        let key = KeyPair::generate().unwrap();
        let certificate = params.signed_by(&key, issuer).unwrap();
        (certificate.der().to_vec(), key.serialize_der())
    }

    fn self_signed_server_certificate(hostname: &str) -> (Vec<u8>, Vec<u8>) {
        let params = CertificateParams::new(vec![hostname.into()]).unwrap();
        let key = KeyPair::generate().unwrap();
        let certificate = params.self_signed(&key).unwrap();
        (certificate.der().to_vec(), key.serialize_der())
    }

    async fn serve_certificate(certificate: Vec<u8>, key: Vec<u8>) -> SocketAddr {
        crate::crypto::install_provider();
        let config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(certificate)],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
            )
            .unwrap();
        let acceptor = TlsAcceptor::from(std::sync::Arc::new(config));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let Ok(mut stream) = acceptor.accept(stream).await else {
                return;
            };
            let mut request = [0; 1024];
            if stream.read(&mut request).await.is_ok() {
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            }
        });
        address
    }

    fn ingress(address: SocketAddr) -> CaddyIngress {
        CaddyIngress::new(
            "http://127.0.0.1:1",
            "/config/apps/http/servers/srv0/routes",
            "apps.example.net",
            address,
        )
        .unwrap()
    }

    #[tokio::test]
    async fn tls_readiness_requires_a_trusted_chain_and_matching_hostname() {
        let (ca, issuer) = new_ca();
        let root = reqwest::Certificate::from_der(ca.der().as_ref()).unwrap();
        let (valid_certificate, valid_key) = signed_server_certificate(HOSTNAME, &issuer);
        let valid_address = serve_certificate(valid_certificate, valid_key).await;
        assert!(ingress(valid_address)
            .tls_probe(HOSTNAME, Some(root.clone()))
            .await
            .unwrap());

        let (self_signed_certificate, self_signed_key) = self_signed_server_certificate(HOSTNAME);
        let self_signed_address = serve_certificate(self_signed_certificate, self_signed_key).await;
        assert!(!ingress(self_signed_address)
            .tls_probe(HOSTNAME, None)
            .await
            .unwrap());

        let (wrong_name_certificate, wrong_name_key) =
            signed_server_certificate("wrong.apps.example.net", &issuer);
        let wrong_name_address = serve_certificate(wrong_name_certificate, wrong_name_key).await;
        assert!(!ingress(wrong_name_address)
            .tls_probe(HOSTNAME, Some(root))
            .await
            .unwrap());
    }
}
