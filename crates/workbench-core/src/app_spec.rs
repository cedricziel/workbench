use serde::{Deserialize, Serialize};
use std::path::Path;

const MAX_CPU_MILLIS: u32 = 4_000;
const MAX_MEMORY_MIB: u32 = 4_096;
const MAX_PROCESSES: u32 = 512;
const MAX_STORAGE_MIB: u32 = 4_096;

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
    pub resources: ResourceBounds,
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
    Secret,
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
        let spec: Self = toml::from_str(source)
            .map_err(|error| crate::Error::InvalidRequest(format!("invalid app spec: {error}")))?;
        spec.validate()?;
        Ok(spec)
    }

    /// Checks the runtime contract and operator hard caps.
    pub fn validate(&self) -> crate::Result<()> {
        if self.version != 1 {
            return Err(invalid("version must be 1"));
        }
        if self.port == 0 {
            return Err(invalid("port must be between 1 and 65535"));
        }
        match (&self.health_check.kind, &self.health_check.path) {
            (HealthCheckKind::Http, Some(path)) if safe_health_path(path) => {}
            (HealthCheckKind::Http, _) => {
                return Err(invalid("HTTP health check requires a safe absolute path"));
            }
            (HealthCheckKind::Tcp, None) => {}
            (HealthCheckKind::Tcp, Some(_)) => {
                return Err(invalid("TCP health check must not include a path"));
            }
        }
        let mut names = std::collections::HashSet::new();
        for variable in &self.env {
            if !valid_env_name(&variable.name) {
                return Err(invalid(format!(
                    "invalid environment variable name `{}`",
                    variable.name
                )));
            }
            if !names.insert(&variable.name) {
                return Err(invalid(format!(
                    "duplicate environment variable `{}`",
                    variable.name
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
}

fn validate_resource(name: &str, request: u32, limit: u32, hard_cap: u32) -> crate::Result<()> {
    if request == 0 || limit == 0 || request > limit {
        return Err(invalid(format!(
            "{name} request and limit must be positive, with request no greater than limit"
        )));
    }
    if limit > hard_cap {
        return Err(invalid(format!(
            "{name} limit exceeds hard cap of {hard_cap}"
        )));
    }
    Ok(())
}

fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some('A'..='Z' | '_'))
        && chars.all(|ch| matches!(ch, 'A'..='Z' | '0'..='9' | '_'))
}

fn safe_health_path(path: &str) -> bool {
    path == "/"
        || (path.starts_with('/')
            && !path.starts_with("//")
            && !path.contains(['\\', '?', '#', '%'])
            && path
                .split('/')
                .skip(1)
                .all(|segment| !segment.is_empty() && segment != "." && segment != ".."))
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

    const VALID: &str = r#"
version = 1
kind = "web"
port = 8080

[health_check]
kind = "http"
path = "/health"

[[env]]
name = "DATABASE_URL"
type = "secret"
required = true
"#;

    #[test]
    fn parses_versioned_spec_and_applies_resource_defaults() {
        let spec = AppSpec::parse(VALID).unwrap();
        assert_eq!(spec.version, 1);
        assert_eq!(spec.kind, RuntimeKind::Web);
        assert_eq!(spec.port, 8080);
        assert_eq!(spec.env[0].value_type, EnvValueType::Secret);
        assert_eq!(spec.resources.requests.cpu_millis, 1_000);
        assert_eq!(spec.resources.limits.storage_mib, 1_024);
    }

    #[test]
    fn rejects_unknown_keys_and_unsafe_paths() {
        assert!(
            AppSpec::parse(&VALID.replace("port = 8080", "port = 8080\nextra = true")).is_err()
        );
        assert!(AppSpec::parse(&VALID.replace("/health", "/../secret")).is_err());
    }

    #[test]
    fn rejects_invalid_ports_duplicate_env_names_and_hard_cap_overages() {
        assert!(AppSpec::parse(&VALID.replace("port = 8080", "port = 0")).is_err());
        let duplicate = format!("{VALID}\n[[env]]\nname = \"DATABASE_URL\"\ntype = \"string\"\n");
        assert!(AppSpec::parse(&duplicate).is_err());
        let over_cap = format!("{VALID}\n[resources.limits]\ncpu_millis = 4001\n");
        assert!(AppSpec::parse(&over_cap).is_err());
    }

    #[test]
    fn oci_digest_is_normalized_and_rejects_malformed_serialized_values() {
        let digest = crate::OciDigest::parse(format!("sha256:{}", "A".repeat(64))).unwrap();
        assert_eq!(digest.as_str(), format!("sha256:{}", "a".repeat(64)));
        assert!(crate::OciDigest::parse("sha512:abcd").is_err());
        assert!(serde_json::from_str::<crate::OciDigest>(&format!(
            "\"sha256:{}\"",
            "z".repeat(64)
        ))
        .is_err());
    }
}
