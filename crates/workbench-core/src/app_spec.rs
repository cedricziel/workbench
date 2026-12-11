use serde::{Deserialize, Serialize};
use std::path::Path;

const MAX_CPU_MILLIS: u32 = 4_000;
const MAX_MEMORY_MIB: u32 = 4_096;
const MAX_PROCESSES: u32 = 512;
const MAX_STORAGE_MIB: u32 = 4_096;
const MAX_HEALTH_PATH_BYTES: usize = 2_048;
const MAX_ENV_NAME_BYTES: usize = 128;
const MAX_ENV_VARS: usize = 64;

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
        if self.env.len() > MAX_ENV_VARS {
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
