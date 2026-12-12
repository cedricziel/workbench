use serde::{Deserialize, Serialize};
use std::path::Path;

const MAX_CPU_MILLIS: u32 = 4_000;
const MAX_MEMORY_MIB: u32 = 4_096;
const MAX_PROCESSES: u32 = 512;
const MAX_STORAGE_MIB: u32 = 4_096;
const MAX_HEALTH_PATH_BYTES: usize = 2_048;
const MAX_ENV_NAME_BYTES: usize = 128;
const MAX_ENV_VARS: usize = 64;
const MAX_SERVICES: usize = 8;
const MAX_SECRETS: usize = 32;
const MAX_SERVICE_NAME_BYTES: usize = 32;

impl Default for AppSpec {
    fn default() -> Self {
        Self {
            version: 1,
            kind: RuntimeKind::Static,
            port: 8080,
            health_check: HealthCheck {
                kind: HealthCheckKind::Http,
                path: Some("/".into()),
            },
            env: Vec::new(),
            services: Vec::new(),
            secrets: Vec::new(),
            resources: ResourceBounds::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppSpec {
    pub version: u8,
    pub kind: RuntimeKind,
    pub port: u16,
    pub health_check: HealthCheck,
    #[serde(default)]
    pub env: Vec<EnvVar>,
    #[serde(default)]
    pub services: Vec<ServiceDeclaration>,
    #[serde(default)]
    pub secrets: Vec<SecretReference>,
    #[serde(default)]
    pub resources: ResourceBounds,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceDeclaration {
    pub name: String,
    pub kind: ServiceKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServiceKind {
    Postgres,
    ObjectStorage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretReference {
    pub name: String,
    pub scope: SecretScope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SecretScope {
    Org,
    Project,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentBinding {
    pub name: String,
    pub source: EnvironmentBindingSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvironmentBindingSource {
    Service {
        name: String,
        field: ServiceBindingField,
    },
    Secret {
        scope: SecretScope,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceBindingField {
    DatabaseUrl,
    Endpoint,
    Bucket,
    AccessKeyId,
    SecretAccessKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeKind {
    Web,
    Static,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HealthCheck {
    pub kind: HealthCheckKind,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthCheckKind {
    Http,
    Tcp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvVar {
    pub name: String,
    #[serde(rename = "type")]
    pub value_type: EnvValueType,
    #[serde(default)]
    pub required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvValueType {
    String,
    Integer,
    Boolean,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceBounds {
    #[serde(default = "ResourceRequests::default")]
    pub requests: ResourceRequests,
    #[serde(default = "ResourceLimits::default")]
    pub limits: ResourceLimits,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceRequests {
    #[serde(default = "default_cpu_millis")]
    pub cpu_millis: u32,
    #[serde(default = "default_memory_mib")]
    pub memory_mib: u32,
    #[serde(default = "default_processes")]
    pub processes: u32,
    #[serde(default = "default_storage_mib")]
    pub storage_mib: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceLimits {
    #[serde(default = "default_cpu_millis")]
    pub cpu_millis: u32,
    #[serde(default = "default_memory_mib")]
    pub memory_mib: u32,
    #[serde(default = "default_processes")]
    pub processes: u32,
    #[serde(default = "default_storage_mib")]
    pub storage_mib: u32,
}

impl Default for ResourceRequests {
    fn default() -> Self {
        Self {
            cpu_millis: default_cpu_millis(),
            memory_mib: default_memory_mib(),
            processes: default_processes(),
            storage_mib: default_storage_mib(),
        }
    }
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            cpu_millis: default_cpu_millis(),
            memory_mib: default_memory_mib(),
            processes: default_processes(),
            storage_mib: default_storage_mib(),
        }
    }
}

impl AppSpec {
    /// Reads and validates the root `workbench.app.toml` file.
    pub fn read_from(root: &Path) -> crate::Result<Self> {
        let path = root.join("workbench.app.toml");
        let metadata = std::fs::symlink_metadata(&path).map_err(|error| {
            crate::Error::InvalidRequest(format!("cannot read workbench.app.toml: {error}"))
        })?;
        if !metadata.file_type().is_file() {
            return Err(invalid("workbench.app.toml must be a regular file"));
        }
        let source = std::fs::read_to_string(path).map_err(|error| {
            crate::Error::InvalidRequest(format!("cannot read workbench.app.toml: {error}"))
        })?;
        Self::parse(&source)
    }

    /// Parses TOML and validates the supported version and runtime bounds.
    pub fn parse(source: &str) -> crate::Result<Self> {
        let mut value: toml::Value = toml::from_str(source)
            .map_err(|error| crate::Error::InvalidRequest(format!("invalid app spec: {error}")))?;
        apply_request_defaults(&mut value);
        let spec: Self = value
            .try_into()
            .map_err(|error| crate::Error::InvalidRequest(format!("invalid app spec: {error}")))?;
        spec.validate()?;
        Ok(spec)
    }

    /// Checks the runtime contract and operator hard caps.
    pub fn validate(&self) -> crate::Result<()> {
        if self.version != 1 {
            return Err(invalid("version must be 1"));
        }
        if self.port < 1024 {
            return Err(invalid("port must be between 1024 and 65535"));
        }
        match (&self.health_check.kind, &self.health_check.path) {
            (HealthCheckKind::Http, Some(path)) if safe_health_path(path) => {}
            (HealthCheckKind::Http, _) => {
                return Err(invalid(format!(
                    "HTTP health check requires a safe absolute path of at most {MAX_HEALTH_PATH_BYTES} bytes"
                )));
            }
            (HealthCheckKind::Tcp, None) => {}
            (HealthCheckKind::Tcp, Some(_)) => {
                return Err(invalid("TCP health check must not include a path"));
            }
        }
        if self.services.len() > MAX_SERVICES {
            return Err(invalid(format!("service count exceeds {MAX_SERVICES}")));
        }
        if self.secrets.len() > MAX_SECRETS {
            return Err(invalid(format!("secret count exceeds {MAX_SECRETS}")));
        }
        let binding_count = self
            .services
            .iter()
            .map(|service| service.environment_bindings().len())
            .sum::<usize>()
            + self.secrets.len();
        if self.env.len() + binding_count > MAX_ENV_VARS {
            return Err(invalid(format!(
                "environment variable count exceeds {MAX_ENV_VARS}"
            )));
        }
        let mut names = std::collections::HashSet::new();
        for variable in &self.env {
            if reserved_env_name(&variable.name) {
                return Err(invalid(format!(
                    "environment variable `{}` is reserved",
                    variable.name
                )));
            }
            if !valid_env_name(&variable.name) {
                return Err(invalid(format!(
                    "invalid environment variable name `{}`",
                    variable.name
                )));
            }
            if !names.insert(variable.name.clone()) {
                return Err(invalid(format!(
                    "duplicate environment variable `{}`",
                    variable.name
                )));
            }
        }
        let mut service_names = std::collections::HashSet::new();
        for service in &self.services {
            if !valid_service_name(&service.name) {
                return Err(invalid(format!("invalid service name `{}`", service.name)));
            }
            if !service_names.insert(&service.name) {
                return Err(invalid(format!(
                    "duplicate service name `{}`",
                    service.name
                )));
            }
        }
        let mut secret_names = std::collections::HashSet::new();
        for secret in &self.secrets {
            if reserved_env_name(&secret.name) {
                return Err(invalid(format!(
                    "secret name `{}` is reserved",
                    secret.name
                )));
            }
            if !valid_env_name(&secret.name) {
                return Err(invalid(format!("invalid secret name `{}`", secret.name)));
            }
            if !secret_names.insert(&secret.name) {
                return Err(invalid(format!("duplicate secret name `{}`", secret.name)));
            }
        }
        for binding in self.environment_bindings() {
            if !valid_env_name(&binding.name) {
                return Err(invalid(format!(
                    "invalid generated environment variable name `{}`",
                    binding.name
                )));
            }
            if !names.insert(binding.name.clone()) {
                return Err(invalid(format!(
                    "duplicate environment variable `{}`",
                    binding.name
                )));
            }
        }
        let requests = &self.resources.requests;
        let limits = &self.resources.limits;
        validate_resource(
            "CPU",
            requests.cpu_millis,
            limits.cpu_millis,
            MAX_CPU_MILLIS,
        )?;
        validate_resource(
            "memory",
            requests.memory_mib,
            limits.memory_mib,
            MAX_MEMORY_MIB,
        )?;
        validate_resource(
            "process",
            requests.processes,
            limits.processes,
            MAX_PROCESSES,
        )?;
        validate_resource(
            "storage",
            requests.storage_mib,
            limits.storage_mib,
            MAX_STORAGE_MIB,
        )?;
        Ok(())
    }

    pub fn environment_bindings(&self) -> Vec<EnvironmentBinding> {
        let mut bindings = self
            .services
            .iter()
            .flat_map(ServiceDeclaration::environment_bindings)
            .collect::<Vec<_>>();
        bindings.extend(self.secrets.iter().map(|secret| EnvironmentBinding {
            name: secret.name.clone(),
            source: EnvironmentBindingSource::Secret {
                scope: secret.scope,
            },
        }));
        bindings
    }
}

impl ServiceDeclaration {
    pub fn environment_bindings(&self) -> Vec<EnvironmentBinding> {
        let prefix = format!(
            "WORKBENCH_SERVICE_{}",
            self.name.to_ascii_uppercase().replace('-', "_")
        );
        let fields: &[(&str, ServiceBindingField)] = match self.kind {
            ServiceKind::Postgres => &[("DATABASE_URL", ServiceBindingField::DatabaseUrl)],
            ServiceKind::ObjectStorage => &[
                ("ENDPOINT", ServiceBindingField::Endpoint),
                ("BUCKET", ServiceBindingField::Bucket),
                ("ACCESS_KEY_ID", ServiceBindingField::AccessKeyId),
                ("SECRET_ACCESS_KEY", ServiceBindingField::SecretAccessKey),
            ],
        };
        fields
            .iter()
            .map(|(suffix, field)| EnvironmentBinding {
                name: format!("{prefix}_{suffix}"),
                source: EnvironmentBindingSource::Service {
                    name: self.name.clone(),
                    field: *field,
                },
            })
            .collect()
    }
}

fn validate_resource(name: &str, request: u32, limit: u32, hard_cap: u32) -> crate::Result<()> {
    if request == 0 || limit == 0 {
        return Err(invalid(format!(
            "{name} request and limit must be positive"
        )));
    }
    if request > limit {
        return Err(invalid(format!("{name} request exceeds limit")));
    }
    if limit > hard_cap {
        return Err(invalid(format!(
            "{name} limit exceeds hard cap of {hard_cap}"
        )));
    }
    Ok(())
}

fn valid_env_name(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_ENV_NAME_BYTES {
        return false;
    }
    let mut chars = name.chars();
    matches!(chars.next(), Some('A'..='Z' | '_'))
        && chars.all(|ch| matches!(ch, 'A'..='Z' | '0'..='9' | '_'))
}

fn valid_service_name(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_SERVICE_NAME_BYTES {
        return false;
    }
    let mut chars = name.chars().peekable();
    if !matches!(chars.next(), Some('a'..='z')) {
        return false;
    }
    let mut separator = None;
    let mut previous_separator = false;
    for ch in chars {
        if matches!(ch, '-' | '_') {
            if previous_separator || separator.is_some_and(|style| style != ch) {
                return false;
            }
            separator = Some(ch);
            previous_separator = true;
        } else if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            previous_separator = false;
        } else {
            return false;
        }
    }
    !previous_separator
}

fn reserved_env_name(name: &str) -> bool {
    matches!(
        name,
        "HOME"
            | "HOST"
            | "HOSTNAME"
            | "LOGNAME"
            | "OLDPWD"
            | "PATH"
            | "PORT"
            | "PWD"
            | "SHELL"
            | "TMPDIR"
            | "USER"
    ) || name.starts_with("LD_")
        || name.starts_with("WORKBENCH_")
}

fn safe_health_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() <= MAX_HEALTH_PATH_BYTES
        && path.starts_with('/')
        && !path.starts_with("//")
        && (path == "/"
            || path
                .split('/')
                .skip(1)
                .all(|segment| !segment.is_empty() && segment != "." && segment != ".."))
        && bytes.iter().enumerate().all(|(index, byte)| {
            if *byte == b'%' {
                return bytes.get(index + 1).is_some_and(u8::is_ascii_hexdigit)
                    && bytes.get(index + 2).is_some_and(u8::is_ascii_hexdigit);
            }
            matches!(
                byte,
                b'A'..=b'Z'
                    | b'a'..=b'z'
                    | b'0'..=b'9'
                    | b'-'
                    | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
                    | b'/'
            )
        })
}

fn apply_request_defaults(value: &mut toml::Value) {
    let Some(resources) = value
        .as_table_mut()
        .and_then(|root| root.get_mut("resources"))
        .and_then(toml::Value::as_table_mut)
    else {
        return;
    };
    let defaults = [
        ("cpu_millis", default_cpu_millis()),
        ("memory_mib", default_memory_mib()),
        ("processes", default_processes()),
        ("storage_mib", default_storage_mib()),
    ]
    .map(|(field, default)| (field, configured_limit(resources, field, default)));
    let requests = resources
        .entry("requests")
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
    let Some(requests) = requests.as_table_mut() else {
        return;
    };
    for (field, request) in defaults {
        requests
            .entry(field)
            .or_insert_with(|| toml::Value::Integer(i64::from(request)));
    }
}

fn configured_limit(
    resources: &toml::map::Map<String, toml::Value>,
    field: &'static str,
    default: u32,
) -> u32 {
    resources
        .get("limits")
        .and_then(toml::Value::as_table)
        .and_then(|limits| limits.get(field))
        .and_then(toml::Value::as_integer)
        .and_then(|limit| u32::try_from(limit).ok())
        .map_or(default, |limit| default.min(limit))
}

fn invalid(message: impl Into<String>) -> crate::Error {
    crate::Error::InvalidRequest(message.into())
}

fn default_cpu_millis() -> u32 {
    1_000
}

fn default_memory_mib() -> u32 {
    512
}

fn default_processes() -> u32 {
    128
}

fn default_storage_mib() -> u32 {
    1_024
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SecretStore, ServiceProvisioner};

    const MANAGED_SERVICES: &str = include_str!("../tests/fixtures/managed-services.toml");

    const VALID: &str = r#"
version = 1
kind = "web"
port = 8080

[health_check]
kind = "http"
path = "/health"

[[env]]
name = "DATABASE_URL"
type = "string"
required = true
"#;

    #[test]
    fn parses_versioned_spec_and_applies_resource_defaults() {
        let spec = AppSpec::parse(VALID).unwrap();
        assert_eq!(spec.version, 1);
        assert_eq!(spec.kind, RuntimeKind::Web);
        assert_eq!(spec.port, 8080);
        assert_eq!(spec.env[0].value_type, EnvValueType::String);
        assert_eq!(spec.resources.requests.cpu_millis, 1_000);
        assert_eq!(spec.resources.limits.storage_mib, 1_024);
    }

    #[test]
    fn parses_managed_service_and_secret_fixtures_into_typed_bindings() {
        let spec = AppSpec::parse(MANAGED_SERVICES).unwrap();
        assert_eq!(spec.services.len(), 2);
        assert_eq!(spec.services[0].kind, ServiceKind::Postgres);
        assert_eq!(spec.services[1].kind, ServiceKind::ObjectStorage);
        assert_eq!(spec.secrets[0].scope, SecretScope::Org);
        assert_eq!(spec.secrets[1].scope, SecretScope::Project);
        let binding_names = spec
            .environment_bindings()
            .into_iter()
            .map(|binding| binding.name)
            .collect::<Vec<_>>();
        assert_eq!(binding_names.len(), 7);
        assert_eq!(binding_names[0], "WORKBENCH_SERVICE_DATABASE_DATABASE_URL");
        assert!(binding_names.contains(&"WORKBENCH_SERVICE_UPLOADS_BUCKET".into()));
        assert!(binding_names.contains(&"PAYMENTS_KEY".into()));
    }

    #[tokio::test]
    async fn rejects_invalid_service_declarations_and_generated_environment_names() {
        let provisioner = crate::testing::FakeServiceProvisioner::new();
        let unsupported = MANAGED_SERVICES.replace("postgres", "redis");
        if let Ok(spec) = AppSpec::parse(&unsupported) {
            provisioner
                .provision(
                    &crate::DeploymentIdentity::Production {
                        org_id: uuid::Uuid::new_v4(),
                        project_id: uuid::Uuid::new_v4(),
                    },
                    &spec.services,
                )
                .await
                .unwrap();
        }
        assert_eq!(provisioner.creation_count(), 0);
        let duplicate =
            format!("{MANAGED_SERVICES}\n[[services]]\nname = \"database\"\nkind = \"postgres\"\n");
        assert!(AppSpec::parse(&duplicate).is_err());
        assert!(
            AppSpec::parse(&MANAGED_SERVICES.replace("scope = \"org\"", "scope = \"global\""))
                .is_err()
        );
        let generated_name_collision = MANAGED_SERVICES.replace(
            "name = \"PAYMENTS_KEY\"",
            "name = \"WORKBENCH_SERVICE_DATABASE_DATABASE_URL\"",
        );
        assert!(AppSpec::parse(&generated_name_collision).is_err());

        let user_claims_service_binding = format!(
            "{MANAGED_SERVICES}\n[[env]]\nname = \"WORKBENCH_SERVICE_DATABASE_DATABASE_URL\"\ntype = \"string\"\n"
        );
        assert!(AppSpec::parse(&user_claims_service_binding).is_err());
    }

    #[test]
    fn documented_managed_service_example_matches_the_parser_fixture() {
        let docs = include_str!(
            "../../../crates/workbench-core/skills/shipping-attempts/references/app-contract.md"
        );
        let example = docs
            .split("```toml\n")
            .nth(2)
            .and_then(|block| block.split("\n```").next())
            .expect("app contract documents a TOML example");
        assert_eq!(
            AppSpec::parse(example).unwrap(),
            AppSpec::parse(MANAGED_SERVICES).unwrap()
        );
    }

    #[tokio::test]
    async fn fake_ports_reuse_provisioned_bindings_resolve_and_deprovision_by_identity() {
        let spec = AppSpec::parse(MANAGED_SERVICES).unwrap();
        let org_id = uuid::Uuid::new_v4();
        let project_id = uuid::Uuid::new_v4();
        let identity = crate::DeploymentIdentity::Production { org_id, project_id };
        let provisioner = crate::testing::FakeServiceProvisioner::new();
        let first = provisioner
            .provision(&identity, &spec.services)
            .await
            .unwrap();
        let second = provisioner
            .provision(&identity, &spec.services)
            .await
            .unwrap();
        assert_eq!(first, second);
        assert_eq!(provisioner.creation_count(), spec.services.len());
        assert_eq!(provisioner.reuse_count(), spec.services.len());
        let preview_one = crate::DeploymentIdentity::Preview {
            org_id,
            project_id,
            attempt_id: uuid::Uuid::new_v4(),
        };
        let preview_two = crate::DeploymentIdentity::Preview {
            org_id,
            project_id,
            attempt_id: uuid::Uuid::new_v4(),
        };
        let first_preview = provisioner
            .provision(&preview_one, &spec.services)
            .await
            .unwrap();
        let second_preview = provisioner
            .provision(&preview_two, &spec.services)
            .await
            .unwrap();
        assert_ne!(first_preview.resources, second_preview.resources);
        assert_eq!(provisioner.creation_count(), spec.services.len() * 3);
        assert_eq!(first.resources.len(), spec.services.len());
        assert_eq!(first.resources[0].host, "services.test");
        assert_eq!(first.resources[0].port, 5432);

        let secrets = crate::testing::FakeSecretStore::new();
        secrets.insert(SecretScope::Org, "MAPS_KEY", "org-secret");
        let missing_project = SecretReference {
            name: "MAPS_KEY".into(),
            scope: SecretScope::Project,
        };
        assert!(secrets
            .resolve_for_deployment(&identity, &[missing_project])
            .await
            .is_err());
        secrets.insert(SecretScope::Project, "MAPS_KEY", "project-secret");
        secrets.insert(SecretScope::Org, "PAYMENTS_KEY", "org-payment");
        let resolved = secrets
            .resolve_for_deployment(&identity, &spec.secrets)
            .await
            .unwrap();
        assert_eq!(resolved.len(), 2);
        let debug = format!("{:?}", resolved[0]);
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains(&resolved[0].value));

        provisioner
            .deprovision(&identity, &spec.services)
            .await
            .unwrap();
        provisioner
            .deprovision(&identity, &spec.services)
            .await
            .unwrap();
        assert_eq!(
            provisioner.deprovision_calls(),
            [identity.clone(), identity]
        );
        assert_eq!(provisioner.resource_count(), spec.services.len() * 2);
    }

    #[test]
    fn rejects_reserved_secret_names_and_caps_declarations_and_bindings() {
        for name in ["PATH", "WORKBENCH_SERVICE_MISSING_DATABASE_URL"] {
            let source = format!("{VALID}\n[[secrets]]\nname = \"{name}\"\nscope = \"project\"\n");
            assert!(AppSpec::parse(&source).is_err(), "accepted secret {name}");
        }
        let services = (0..=MAX_SERVICES)
            .map(|index| format!("\n[[services]]\nname = \"s{index}\"\nkind = \"postgres\"\n"))
            .collect::<String>();
        assert!(AppSpec::parse(&format!("{VALID}{services}")).is_err());
        let secrets = (0..=MAX_SECRETS)
            .map(|index| format!("\n[[secrets]]\nname = \"SECRET_{index}\"\nscope = \"project\"\n"))
            .collect::<String>();
        assert!(AppSpec::parse(&format!("{VALID}{secrets}")).is_err());
        let bindings = (0..MAX_SERVICES)
            .map(|index| {
                format!("\n[[services]]\nname = \"service{index}\"\nkind = \"object-storage\"\n")
            })
            .collect::<String>();
        let secrets = (0..MAX_SECRETS - 1)
            .map(|index| format!("\n[[secrets]]\nname = \"SECRET_{index}\"\nscope = \"project\"\n"))
            .collect::<String>();
        let at_binding_cap = format!("{VALID}{bindings}{secrets}");
        assert!(AppSpec::parse(&at_binding_cap).is_ok());
        assert!(AppSpec::parse(&format!(
            "{at_binding_cap}\n[[env]]\nname = \"EXTRA\"\ntype = \"string\"\n"
        ))
        .is_err());
    }

    #[test]
    fn service_names_use_one_separator_style_without_trailing_separators() {
        let valid = ["a-b", "a_b"];
        for name in valid {
            let source = format!("{VALID}\n[[services]]\nname = \"{name}\"\nkind = \"postgres\"\n");
            assert!(AppSpec::parse(&source).is_ok(), "rejected service {name}");
        }
        for name in [
            "a-",
            "a_",
            "a--b",
            "a__b",
            "a-_b",
            &format!("a{}", "b".repeat(32)),
        ] {
            let source = format!("{VALID}\n[[services]]\nname = \"{name}\"\nkind = \"postgres\"\n");
            assert!(AppSpec::parse(&source).is_err(), "accepted service {name}");
        }
    }

    #[test]
    fn applies_lower_limits_to_omitted_requests() {
        let spec = AppSpec::parse(&format!(
            "{VALID}\n[resources.limits]\ncpu_millis = 500\nmemory_mib = 256\nprocesses = 20\nstorage_mib = 64\n"
        ))
        .unwrap();
        assert_eq!(spec.resources.requests.cpu_millis, 500);
        assert_eq!(spec.resources.requests.memory_mib, 256);
        assert_eq!(spec.resources.requests.processes, 20);
        assert_eq!(spec.resources.requests.storage_mib, 64);
    }

    #[test]
    fn rejects_unknown_fields_and_invalid_contract_values() {
        for (source, message) in [
            (
                VALID.replace("port = 8080", "port = 8080\nextra = true"),
                "unknown field `extra`",
            ),
            (
                VALID.replace("kind = \"http\"", "kind = \"http\"\nextra = true"),
                "unknown field `extra`",
            ),
            (
                VALID.replace("type = \"string\"", "type = \"string\"\nextra = true"),
                "unknown field `extra`",
            ),
            (
                format!("{VALID}\n[resources]\nextra = true\n"),
                "unknown field `extra`",
            ),
            (
                format!("{VALID}\n[resources.requests]\nextra = true\n"),
                "unknown field `extra`",
            ),
            (
                format!("{VALID}\n[resources.limits]\nextra = true\n"),
                "unknown field `extra`",
            ),
        ] {
            assert_error(&source, message);
        }
        assert_error(
            &VALID.replace("version = 1", "version = 2"),
            "version must be 1",
        );
        assert_error(
            &VALID.replace("/health", "/../secret"),
            "safe absolute path",
        );
        assert_error(
            &VALID.replace("/health", "/health?x=1"),
            "safe absolute path",
        );
        assert_error(
            &VALID.replace("kind = \"http\"", "kind = \"tcp\""),
            "TCP health check must not include a path",
        );
        for name in [
            "PATH",
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "HOME",
            "PORT",
            "HOSTNAME",
            "WORKBENCH_TOKEN",
        ] {
            assert_error(
                &VALID.replace("DATABASE_URL", name),
                &format!("environment variable `{name}` is reserved"),
            );
        }
    }

    #[test]
    fn accepts_only_bounded_ascii_rfc3986_health_paths() {
        let valid = VALID.replace("/health", "/health/v1;ready=yes");
        assert!(AppSpec::parse(&valid).is_ok());
        assert!(AppSpec::parse(&with_path("/health%20check")).is_ok());
        for path in ["/h with space", "/h\ttab", "/h\nline", "/h\révil", "/café"] {
            assert_error(
                &with_path(path),
                "HTTP health check requires a safe absolute path",
            );
        }
        assert_error(&with_path("/bad%GG"), "safe absolute path");
        assert_error(
            &VALID.replace(
                "/health",
                &format!("/{}", "a".repeat(MAX_HEALTH_PATH_BYTES)),
            ),
            "HTTP health check requires a safe absolute path",
        );
        assert!(safe_health_path(&format!(
            "/{}",
            "a".repeat(MAX_HEALTH_PATH_BYTES - 1)
        )));
    }

    #[test]
    fn rejects_privileged_ports_bad_env_names_and_requests_above_limits() {
        assert_error(
            &VALID.replace("port = 8080", "port = 1023"),
            "port must be between 1024",
        );
        assert!(AppSpec::parse(&VALID.replace("port = 8080", "port = 1024")).is_ok());
        assert!(AppSpec::parse(&VALID.replace("port = 8080", "port = 65535")).is_ok());
        assert!(AppSpec::parse(&VALID.replace("port = 8080", "port = 65536")).is_err());
        let duplicate = format!("{VALID}\n[[env]]\nname = \"DATABASE_URL\"\ntype = \"string\"\n");
        assert_error(&duplicate, "duplicate environment variable `DATABASE_URL`");
        assert_error(
            &VALID.replace("name = \"DATABASE_URL\"", "name = \"lowercase\""),
            "invalid environment variable name `lowercase`",
        );
        assert_error(
            &format!(
                "{VALID}\n[resources.requests]\ncpu_millis = 501\n[resources.limits]\ncpu_millis = 500\n"
            ),
            "CPU request exceeds limit",
        );
    }

    #[test]
    fn accepts_each_hard_cap_and_rejects_the_next_value() {
        for (field, cap, request) in [
            ("cpu_millis", MAX_CPU_MILLIS, default_cpu_millis()),
            ("memory_mib", MAX_MEMORY_MIB, default_memory_mib()),
            ("processes", MAX_PROCESSES, default_processes()),
            ("storage_mib", MAX_STORAGE_MIB, default_storage_mib()),
        ] {
            let at_cap = format!("{VALID}\n[resources.limits]\n{field} = {cap}\n");
            let spec = AppSpec::parse(&at_cap).unwrap();
            assert_eq!(
                resource_value(&spec.resources.requests, field),
                request.min(cap)
            );
            let over = format!("{VALID}\n[resources.limits]\n{field} = {}\n", cap + 1);
            assert_error(&over, &format!("limit exceeds hard cap of {cap}"));
        }
    }

    #[test]
    fn rejects_environment_count_and_name_boundaries() {
        let exactly_at_cap = format!("{VALID}\n{}", extra_envs(MAX_ENV_VARS - 1));
        assert!(AppSpec::parse(&exactly_at_cap).is_ok());
        let over_cap = format!("{VALID}\n{}", extra_envs(MAX_ENV_VARS));
        assert_error(&over_cap, "environment variable count exceeds 64");
        let at_name_cap = "A".repeat(MAX_ENV_NAME_BYTES);
        assert!(AppSpec::parse(&VALID.replace("DATABASE_URL", &at_name_cap)).is_ok());
        let over_name_cap = "A".repeat(MAX_ENV_NAME_BYTES + 1);
        assert_error(
            &VALID.replace("DATABASE_URL", &over_name_cap),
            "invalid environment variable name",
        );
    }

    #[cfg(unix)]
    #[test]
    fn read_from_rejects_symlinked_spec_files() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target.toml");
        std::fs::write(&target, VALID).unwrap();
        std::os::unix::fs::symlink(&target, root.path().join("workbench.app.toml")).unwrap();
        assert_error_result(AppSpec::read_from(root.path()), "regular file");
    }

    #[test]
    fn app_json_only_project_has_no_runtime_contract() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("index.html"), "<h1>legacy</h1>").unwrap();
        std::fs::write(
            root.path().join("app.json"),
            r#"{"name":"legacy","kind":"static","entry":"index.html"}"#,
        )
        .unwrap();
        assert_error_result(AppSpec::read_from(root.path()), "workbench.app.toml");
    }

    fn assert_error(source: &str, message: &str) {
        assert_error_result(AppSpec::parse(source), message);
    }

    fn with_path(path: &str) -> String {
        VALID.replace(
            "path = \"/health\"",
            &format!("path = {}", toml::Value::String(path.to_owned())),
        )
    }

    fn extra_envs(count: usize) -> String {
        (0..count)
            .map(|index| format!("[[env]]\nname = \"APP_{index}\"\ntype = \"string\"\n"))
            .collect()
    }

    fn assert_error_result(result: crate::Result<AppSpec>, message: &str) {
        let error = result.unwrap_err().to_string();
        assert!(error.contains(message), "expected `{message}` in `{error}`");
    }

    fn resource_value(resources: &ResourceRequests, field: &str) -> u32 {
        match field {
            "cpu_millis" => resources.cpu_millis,
            "memory_mib" => resources.memory_mib,
            "processes" => resources.processes,
            "storage_mib" => resources.storage_mib,
            _ => unreachable!(),
        }
    }
}
