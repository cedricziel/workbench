use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

pub type JobId = Uuid;

/// What a caller asks the factory to build.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildRequest {
    pub prompt: String,
    #[serde(default)]
    pub name: Option<String>,
}

/// Pipeline position of a job. `Failed` is terminal; so is `Deployed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Queued,
    Generating,
    Building,
    Deploying,
    Deployed,
    Failed,
}

impl Stage {
    pub fn is_terminal(self) -> bool {
        matches!(self, Stage::Deployed | Stage::Failed)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogLine {
    pub at: DateTime<Utc>,
    pub message: String,
}

/// What kind of runtime the generated project expects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppKind {
    Static,
}

/// Every generated project ships an `app.json` with this shape. Builders and
/// deployers read it instead of guessing from file names.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub kind: AppKind,
    /// Path inside the project that should be served, e.g. `index.html`.
    pub entry: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Output of the agent stage: a directory plus the manifest it wrote.
#[derive(Debug, Clone)]
pub struct GeneratedProject {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

/// Output of the build stage: the immutable tree that gets deployed.
#[derive(Debug, Clone)]
pub struct Artifact {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

/// Where an artifact ended up.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deployment {
    pub url: String,
    /// Adapter-specific locator (filesystem path, image tag, service name...).
    pub target: String,
    pub adapter: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: JobId,
    pub name: String,
    pub prompt: String,
    pub stage: Stage,
    pub logs: Vec<LogLine>,
    pub deployment: Option<Deployment>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Job {
    pub fn new(request: &BuildRequest) -> Self {
        let now = Utc::now();
        let name = request
            .name
            .as_deref()
            .map(slugify)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let from_prompt = slugify(&request.prompt);
                if from_prompt.is_empty() {
                    "app".to_string()
                } else {
                    from_prompt
                }
            });
        Self {
            id: Uuid::new_v4(),
            name,
            prompt: request.prompt.clone(),
            stage: Stage::Queued,
            logs: vec![LogLine {
                at: now,
                message: "request queued".to_string(),
            }],
            deployment: None,
            error: None,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn log(&mut self, message: impl Into<String>) {
        let now = Utc::now();
        self.logs.push(LogLine {
            at: now,
            message: message.into(),
        });
        self.updated_at = now;
    }

    pub fn to_request(&self) -> BuildRequest {
        BuildRequest {
            prompt: self.prompt.clone(),
            name: Some(self.name.clone()),
        }
    }
}

/// Lowercase, hyphen-separated ASCII. Falls back to nothing rather than
/// emitting invalid path characters.
pub fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(ch.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_normalizes_prompts() {
        assert_eq!(slugify("A small Todo App!"), "a-small-todo-app");
        assert_eq!(slugify("  ---  "), "");
        assert_eq!(slugify("Ünïcode"), "n-code");
    }

    #[test]
    fn job_name_falls_back_when_prompt_has_no_ascii() {
        let job = Job::new(&BuildRequest {
            prompt: "✨".into(),
            name: None,
        });
        assert_eq!(job.name, "app");
        assert_eq!(job.stage, Stage::Queued);
    }
}
