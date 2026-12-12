use reqwest::{Client, Method, StatusCode};
use serde_json::{json, Value};
use workbench_core::{Error, Ingress, IngressRoute, Result};

pub const APPS_BASE_DOMAIN_ENV: &str = "WORKBENCH_APPS_BASE_DOMAIN";

#[derive(Clone)]
pub struct CaddyIngress {
    client: Client,
    admin_url: String,
    base_domain: String,
}

impl CaddyIngress {
    pub fn new(admin_url: impl Into<String>, base_domain: impl Into<String>) -> Result<Self> {
        crate::crypto::install_provider();
        let admin_url = admin_url.into().trim_end_matches('/').to_string();
        let url = url::Url::parse(&admin_url)
            .map_err(|_| Error::Config("Caddy admin URL must be an HTTP URL".into()))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(Error::Config("Caddy admin URL must be an HTTP URL".into()));
        }
        let base_domain = validate_domain(&base_domain.into())?;
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| Error::Config(format!("could not create Caddy client: {e}")))?;
        Ok(Self {
            client,
            admin_url,
            base_domain,
        })
    }

    pub fn from_env(admin_url: impl Into<String>) -> Result<Self> {
        let domain = std::env::var(APPS_BASE_DOMAIN_ENV)
            .map_err(|_| Error::Config(format!("{APPS_BASE_DOMAIN_ENV} must be set")))?;
        Self::new(admin_url, domain)
    }

    pub fn base_domain(&self) -> &str {
        &self.base_domain
    }

    fn hostname(&self, route: &IngressRoute) -> Result<String> {
        validate_label(&route.org_label)?;
        validate_label(&route.project_label)?;
        let name = match route.attempt_id {
            Some(attempt) => format!("{}.{}.{}", attempt, route.project_label, route.org_label),
            None => format!("{}.{}", route.project_label, route.org_label),
        };
        Ok(format!("{name}.{}", self.base_domain))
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
            || parsed.port().is_none()
        {
            return Err(Error::Deploy(
                "ingress target must be an http origin with an explicit port".into(),
            ));
        }
        Ok(parsed.origin().ascii_serialization())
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
        request
            .send()
            .await
            .map_err(|e| Error::Deploy(format!("Caddy admin API request failed: {e}")))
    }
}

#[async_trait::async_trait]
impl Ingress for CaddyIngress {
    fn name(&self) -> &'static str {
        "caddy"
    }

    async fn switch(&self, route: &IngressRoute) -> Result<()> {
        let hostname = self.hostname(route)?;
        let target = self.target(&route.target)?;
        let id = format!("workbench-{hostname}");
        let config = json!({
            "@id": id,
            "match": [{"host": [hostname]}],
            "handle": [{"handler": "reverse_proxy", "upstreams": [{"dial": target.trim_start_matches("http://")}]}],
            "terminal": true
        });
        let response = self
            .request(Method::PUT, &format!("/id/{id}"), Some(config))
            .await?;
        if !response.status().is_success() {
            return Err(Error::Deploy(format!(
                "Caddy route update failed with status {}",
                response.status()
            )));
        }
        Ok(())
    }

    async fn remove(&self, route: &IngressRoute) -> Result<()> {
        let hostname = self.hostname(route)?;
        let id = format!("workbench-{hostname}");
        let response = self
            .request(Method::DELETE, &format!("/id/{id}"), None)
            .await?;
        if response.status().is_success() || response.status() == StatusCode::NOT_FOUND {
            return Ok(());
        }
        Err(Error::Deploy(format!(
            "Caddy route removal failed with status {}",
            response.status()
        )))
    }

    async fn tls_ready(&self, hostname: &str) -> Result<bool> {
        validate_hostname(hostname)?;
        if !hostname.ends_with(&format!(".{}", self.base_domain)) {
            return Ok(false);
        }
        let response = self
            .request(Method::GET, "/config/apps/tls/automation/policies", None)
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(false);
        }
        if !response.status().is_success() {
            return Err(Error::Deploy(format!(
                "Caddy TLS readiness check failed with status {}",
                response.status()
            )));
        }
        let value: Value = response
            .json()
            .await
            .map_err(|_| Error::Deploy("Caddy returned invalid TLS policy JSON".into()))?;
        Ok(value.as_array().is_some_and(|policies| {
            policies.iter().any(|policy| {
                policy
                    .get("subjects")
                    .and_then(Value::as_array)
                    .is_some_and(|hosts| {
                        hosts.iter().any(|h| {
                            h.as_str() == Some(hostname)
                                || h.as_str() == Some(&format!("*.{}", self.base_domain))
                        })
                    })
            })
        }))
    }
}

fn validate_label(label: &str) -> Result<()> {
    if label.is_empty()
        || label.len() > 63
        || label.starts_with('-')
        || label.ends_with('-')
        || !label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(Error::Deploy("invalid hostname label".into()));
    }
    Ok(())
}

fn validate_hostname(host: &str) -> Result<()> {
    if host.len() > 253
        || host.ends_with('.')
        || host.contains('/')
        || host.contains(':')
        || host.parse::<std::net::IpAddr>().is_ok()
    {
        return Err(Error::Deploy("invalid hostname".into()));
    }
    for label in host.split('.') {
        validate_label(label)?;
    }
    Ok(())
}

fn validate_domain(domain: &str) -> Result<String> {
    let domain = domain
        .strip_suffix('.')
        .unwrap_or(domain)
        .to_ascii_lowercase();
    validate_hostname(&domain)
        .map_err(|_| Error::Config(format!("{APPS_BASE_DOMAIN_ENV} must be a DNS hostname")))?;
    if !domain.contains('.') {
        return Err(Error::Config(format!(
            "{APPS_BASE_DOMAIN_ENV} must contain at least two labels"
        )));
    }
    Ok(domain)
}
