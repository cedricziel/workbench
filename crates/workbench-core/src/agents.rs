//! Event-driven agent definitions, skills, triggers, and runs.

use crate::domain::LogLine;
use crate::skills::{self, SKILL_FILE};
use crate::webhook::{Forge, WebhookEvent, WebhookEventKind};
use crate::{Error, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAX_NAME_LEN: usize = 48;
pub const MAX_DESCRIPTION_LEN: usize = 1024;
pub const MAX_AGENT_PROMPT_LEN: usize = 64 * 1024;
pub const MAX_SKILL_BODY_LEN: usize = 64 * 1024;
pub const MAX_TRIGGER_PROMPT_LEN: usize = 8 * 1024;
pub const MAX_SKILLS_PER_AGENT: usize = 16;
pub const MAX_REPOSITORY_PATTERNS: usize = 16;
pub const MAX_REPOSITORY_PATTERN_LEN: usize = 128;
pub const DEFAULT_MAX_TURNS: u8 = 8;
pub const MAX_TURNS: u8 = 16;

/// Tools an event agent may use. The first four read; `post_comment` is the
/// only write and is scoped to the triggering issue or pull request.
pub const AGENT_TOOLS: &[&str] = &[
    "list_files",
    "read_file",
    "search",
    "git_diff",
    "post_comment",
];

pub const PLACEHOLDERS: &[&str] = &[
    "repository",
    "full_name",
    "number",
    "title",
    "body",
    "actor",
    "url",
    "action",
    "head_sha",
    "ref",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentDefinition {
    pub name: String,
    pub description: String,
    pub system_prompt: String,
    pub tools: Vec<String>,
    pub skills: Vec<String>,
    pub max_turns: u8,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl AgentDefinition {
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        system_prompt: impl Into<String>,
        tools: Vec<String>,
        skills: Vec<String>,
        max_turns: Option<u8>,
    ) -> Self {
        let now = Utc::now();
        Self {
            name: name.into(),
            description: description.into(),
            system_prompt: system_prompt.into(),
            tools,
            skills,
            max_turns: max_turns.unwrap_or(DEFAULT_MAX_TURNS),
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AgentPatch {
    pub description: Option<String>,
    pub system_prompt: Option<String>,
    pub tools: Option<Vec<String>>,
    pub skills: Option<Vec<String>>,
    pub max_turns: Option<u8>,
}

impl AgentDefinition {
    pub fn apply(&mut self, patch: AgentPatch) {
        if let Some(value) = patch.description {
            self.description = value;
        }
        if let Some(value) = patch.system_prompt {
            self.system_prompt = value;
        }
        if let Some(value) = patch.tools {
            self.tools = value;
        }
        if let Some(value) = patch.skills {
            self.skills = value;
        }
        if let Some(value) = patch.max_turns {
            self.max_turns = value;
        }
        self.updated_at = Utc::now();
    }
}

/// One file in a skill's manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFile {
    /// Path relative to the skill directory.
    pub path: String,
    pub size: usize,
    /// `sha256:` followed by 64 lowercase hex digits.
    pub digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub body: String,
    /// Built-in skills ship with the factory and are never stored.
    pub builtin: bool,
    pub files: Vec<SkillFile>,
    /// `None` for built-in skills.
    pub created_at: Option<DateTime<Utc>>,
    /// `None` for built-in skills.
    pub updated_at: Option<DateTime<Utc>>,
}

impl Skill {
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        let now = Utc::now();
        Self::stored(name, description, body, now, now)
    }

    /// A user-defined skill, as read back from the event store.
    pub fn stored(
        name: impl Into<String>,
        description: impl Into<String>,
        body: impl Into<String>,
        created_at: DateTime<Utc>,
        updated_at: DateTime<Utc>,
    ) -> Self {
        let mut skill = Self {
            name: name.into(),
            description: description.into(),
            body: body.into(),
            builtin: false,
            files: Vec::new(),
            created_at: Some(created_at),
            updated_at: Some(updated_at),
        };
        skill.refresh_files();
        skill
    }

    fn refresh_files(&mut self) {
        self.files = vec![skills::file_entry(SKILL_FILE, &self.skill_md())];
    }

    /// The skill's `SKILL.md`, byte-for-byte what `read_skill_file` returns.
    pub fn skill_md(&self) -> String {
        skills::render_skill_md(&self.name, &self.description, &self.body)
    }
}

#[derive(Debug, Clone, Default)]
pub struct SkillPatch {
    pub description: Option<String>,
    pub body: Option<String>,
}

impl Skill {
    pub fn apply(&mut self, patch: SkillPatch) {
        if let Some(value) = patch.description {
            self.description = value;
        }
        if let Some(value) = patch.body {
            self.body = value;
        }
        self.refresh_files();
        self.updated_at = Some(Utc::now());
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trigger {
    pub id: Uuid,
    pub name: String,
    pub agent: String,
    pub provider: Forge,
    pub event: WebhookEventKind,
    pub actions: Vec<String>,
    pub repositories: Vec<String>,
    pub prompt: String,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Trigger {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: impl Into<String>,
        agent: impl Into<String>,
        provider: Forge,
        event: WebhookEventKind,
        actions: Vec<String>,
        repositories: Vec<String>,
        prompt: impl Into<String>,
        enabled: bool,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            agent: agent.into(),
            provider,
            event,
            actions,
            repositories,
            prompt: prompt.into(),
            enabled,
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TriggerPatch {
    pub name: Option<String>,
    pub agent: Option<String>,
    pub provider: Option<Forge>,
    pub event: Option<WebhookEventKind>,
    pub actions: Option<Vec<String>>,
    pub repositories: Option<Vec<String>>,
    pub prompt: Option<String>,
    pub enabled: Option<bool>,
}

impl Trigger {
    pub fn apply(&mut self, patch: TriggerPatch) {
        if let Some(value) = patch.name {
            self.name = value;
        }
        if let Some(value) = patch.agent {
            self.agent = value;
        }
        if let Some(value) = patch.provider {
            self.provider = value;
        }
        if let Some(value) = patch.event {
            self.event = value;
        }
        if let Some(value) = patch.actions {
            self.actions = value;
        }
        if let Some(value) = patch.repositories {
            self.repositories = value;
        }
        if let Some(value) = patch.prompt {
            self.prompt = value;
        }
        if let Some(value) = patch.enabled {
            self.enabled = value;
        }
        self.updated_at = Utc::now();
    }

    pub fn matches(&self, event: &WebhookEvent) -> bool {
        self.enabled
            && self.provider == event.provider
            && self.event == event.kind
            && (self.actions.is_empty()
                || self.actions.iter().any(|action| action == &event.action))
            && repository_matches(&self.repositories, &event.repository.full_name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
}

impl RunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            RunStatus::Queued => "queued",
            RunStatus::Running => "running",
            RunStatus::Succeeded => "succeeded",
            RunStatus::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "queued" => Some(RunStatus::Queued),
            "running" => Some(RunStatus::Running),
            "succeeded" => Some(RunStatus::Succeeded),
            "failed" => Some(RunStatus::Failed),
            _ => None,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, RunStatus::Succeeded | RunStatus::Failed)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    pub id: Uuid,
    pub delivery_id: Option<Uuid>,
    pub agent: String,
    pub trigger: String,
    pub status: RunStatus,
    pub repository: String,
    pub number: Option<u64>,
    pub head_sha: Option<String>,
    pub prompt: String,
    pub logs: Vec<LogLine>,
    pub output: Option<String>,
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Run {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        delivery_id: Uuid,
        agent: impl Into<String>,
        trigger: impl Into<String>,
        repository: impl Into<String>,
        number: Option<u64>,
        head_sha: Option<String>,
        prompt: impl Into<String>,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4(),
            delivery_id: Some(delivery_id),
            agent: agent.into(),
            trigger: trigger.into(),
            status: RunStatus::Queued,
            repository: repository.into(),
            number,
            head_sha,
            prompt: prompt.into(),
            logs: vec![LogLine {
                at: now,
                message: "run queued".to_string(),
            }],
            output: None,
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
}

pub fn validate_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > MAX_NAME_LEN {
        return Err(Error::InvalidRequest(format!(
            "name must be 1-{MAX_NAME_LEN} characters"
        )));
    }
    if name.starts_with('-') || name.ends_with('-') {
        return Err(Error::InvalidRequest(
            "name must not start or end with a hyphen".to_string(),
        ));
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
    {
        return Err(Error::InvalidRequest(
            "name must be lowercase ASCII letters, digits, and hyphens".to_string(),
        ));
    }
    Ok(())
}

pub fn validate_agent(agent: &AgentDefinition) -> Result<()> {
    validate_name(&agent.name)?;
    validate_description(&agent.description)?;
    if agent.system_prompt.trim().is_empty() {
        return Err(Error::InvalidRequest(
            "system_prompt must not be empty".to_string(),
        ));
    }
    if agent.system_prompt.len() > MAX_AGENT_PROMPT_LEN {
        return Err(Error::InvalidRequest(format!(
            "system_prompt must be at most {MAX_AGENT_PROMPT_LEN} bytes"
        )));
    }
    if agent.tools.is_empty() {
        return Err(Error::InvalidRequest(
            "tools must list at least one tool".to_string(),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for tool in &agent.tools {
        if !AGENT_TOOLS.contains(&tool.as_str()) {
            return Err(Error::InvalidRequest(format!("unknown tool `{tool}`")));
        }
        if !seen.insert(tool) {
            return Err(Error::InvalidRequest(format!("duplicate tool `{tool}`")));
        }
    }
    if agent.skills.len() > MAX_SKILLS_PER_AGENT {
        return Err(Error::InvalidRequest(format!(
            "skills must list at most {MAX_SKILLS_PER_AGENT} entries"
        )));
    }
    let mut seen = std::collections::HashSet::new();
    for skill in &agent.skills {
        validate_name(skill)?;
        if skills::is_builtin(skill) {
            return Err(Error::InvalidRequest(format!(
                "skill `{skill}` is built in; agents use stored skills only"
            )));
        }
        if !seen.insert(skill) {
            return Err(Error::InvalidRequest(format!("duplicate skill `{skill}`")));
        }
    }
    if agent.max_turns == 0 || agent.max_turns > MAX_TURNS {
        return Err(Error::InvalidRequest(format!(
            "max_turns must be between 1 and {MAX_TURNS}"
        )));
    }
    Ok(())
}

pub fn validate_skill(skill: &Skill) -> Result<()> {
    validate_name(&skill.name)?;
    if skill.name.contains("--") {
        return Err(Error::InvalidRequest(
            "skill names must not contain consecutive hyphens".to_string(),
        ));
    }
    validate_description(&skill.description)?;
    if skill.body.trim().is_empty() {
        return Err(Error::InvalidRequest("body must not be empty".to_string()));
    }
    if skill.body.len() > MAX_SKILL_BODY_LEN {
        return Err(Error::InvalidRequest(format!(
            "body must be at most {MAX_SKILL_BODY_LEN} bytes"
        )));
    }
    Ok(())
}

pub fn validate_trigger(trigger: &Trigger) -> Result<()> {
    validate_name(&trigger.name)?;
    validate_name(&trigger.agent)?;
    if trigger.event == WebhookEventKind::Unsupported {
        return Err(Error::InvalidRequest(
            "unsupported events cannot be triggers".to_string(),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for action in &trigger.actions {
        if action.trim().is_empty() || action.len() > 64 {
            return Err(Error::InvalidRequest(
                "actions must be non-empty and at most 64 bytes".to_string(),
            ));
        }
        if !seen.insert(action) {
            return Err(Error::InvalidRequest(format!(
                "duplicate action `{action}`"
            )));
        }
    }
    if trigger.repositories.len() > MAX_REPOSITORY_PATTERNS {
        return Err(Error::InvalidRequest(format!(
            "repositories must list at most {MAX_REPOSITORY_PATTERNS} patterns"
        )));
    }
    for pattern in &trigger.repositories {
        if pattern.is_empty() || pattern.len() > MAX_REPOSITORY_PATTERN_LEN {
            return Err(Error::InvalidRequest(format!(
                "repository patterns must be 1-{MAX_REPOSITORY_PATTERN_LEN} characters"
            )));
        }
        if !pattern
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '*' | '/' | '-'))
        {
            return Err(Error::InvalidRequest(format!(
                "invalid repository pattern `{pattern}`"
            )));
        }
    }
    if trigger.prompt.trim().is_empty() {
        return Err(Error::InvalidRequest(
            "prompt must not be empty".to_string(),
        ));
    }
    if trigger.prompt.len() > MAX_TRIGGER_PROMPT_LEN {
        return Err(Error::InvalidRequest(format!(
            "prompt must be at most {MAX_TRIGGER_PROMPT_LEN} bytes"
        )));
    }
    validate_placeholders(&trigger.prompt)
}

fn validate_description(description: &str) -> Result<()> {
    if description.trim().is_empty() {
        return Err(Error::InvalidRequest(
            "description must not be empty".to_string(),
        ));
    }
    if description.len() > MAX_DESCRIPTION_LEN {
        return Err(Error::InvalidRequest(format!(
            "description must be at most {MAX_DESCRIPTION_LEN} bytes"
        )));
    }
    Ok(())
}

fn validate_placeholders(prompt: &str) -> Result<()> {
    let mut rest = prompt;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            return Err(Error::InvalidRequest(
                "prompt has an unterminated placeholder".to_string(),
            ));
        };
        let name = &after[..end];
        if !PLACEHOLDERS.contains(&name) {
            return Err(Error::InvalidRequest(format!(
                "unknown placeholder `{{{{{name}}}}}`"
            )));
        }
        rest = &after[end + 2..];
    }
    if rest.contains("}}") {
        return Err(Error::InvalidRequest(
            "prompt has an unmatched `}}`".to_string(),
        ));
    }
    Ok(())
}

pub fn render_prompt(template: &str, event: &WebhookEvent) -> Result<String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            return Err(Error::InvalidRequest(
                "trigger prompt has an unterminated placeholder".to_string(),
            ));
        };
        let name = &after[..end];
        out.push_str(&placeholder_value(name, event)?);
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

fn placeholder_value(name: &str, event: &WebhookEvent) -> Result<String> {
    let missing = || Error::InvalidRequest(format!("trigger requires {name}"));
    match name {
        "repository" => Ok(event.repository.name.clone()),
        "full_name" => Ok(event.repository.full_name.clone()),
        "number" => event
            .number
            .map(|value| value.to_string())
            .ok_or_else(missing),
        "title" => event.title.clone().ok_or_else(missing),
        "body" => event.body.clone().ok_or_else(missing),
        "actor" => Ok(event.actor.clone()),
        "url" => event.url.clone().ok_or_else(missing),
        "action" => Ok(event.action.clone()),
        "head_sha" => event.head_sha.clone().ok_or_else(missing),
        "ref" => event.reference.clone().ok_or_else(missing),
        other => Err(Error::InvalidRequest(format!(
            "unknown placeholder `{{{{{other}}}}}`"
        ))),
    }
}

pub fn repository_matches(patterns: &[String], full_name: &str) -> bool {
    patterns.is_empty()
        || patterns
            .iter()
            .any(|pattern| glob_matches(pattern, full_name))
}

/// Case-insensitive glob with `*`. Repository names are case-insensitive on
/// both supported forges.
pub fn glob_matches(pattern: &str, value: &str) -> bool {
    let pattern: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let value: Vec<char> = value.to_ascii_lowercase().chars().collect();
    let (mut pattern_index, mut value_index) = (0, 0);
    let mut star = None;
    let mut resume = 0;
    while value_index < value.len() {
        if pattern_index < pattern.len() && pattern[pattern_index] == value[value_index] {
            pattern_index += 1;
            value_index += 1;
        } else if pattern_index < pattern.len() && pattern[pattern_index] == '*' {
            star = Some(pattern_index);
            pattern_index += 1;
            resume = value_index;
        } else if let Some(star_index) = star {
            pattern_index = star_index + 1;
            resume += 1;
            value_index = resume;
        } else {
            return false;
        }
    }
    while pattern_index < pattern.len() && pattern[pattern_index] == '*' {
        pattern_index += 1;
    }
    pattern_index == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webhook::RepoRef;

    fn event(kind: WebhookEventKind, action: &str) -> WebhookEvent {
        WebhookEvent {
            provider: Forge::Forgejo,
            kind,
            delivery_id: "delivery-1".to_string(),
            event: kind.as_str().to_string(),
            action: action.to_string(),
            actor: "alice".to_string(),
            repository: RepoRef {
                owner: "acme".to_string(),
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                html_url: "https://code.example.test/acme/widgets".to_string(),
            },
            number: Some(7),
            title: Some("Add search".to_string()),
            body: Some("Adds a search box.".to_string()),
            url: Some("https://code.example.test/acme/widgets/pulls/7".to_string()),
            head_sha: Some("abc123".to_string()),
            base_ref: Some("main".to_string()),
            reference: Some("feature/search".to_string()),
        }
    }

    fn agent() -> AgentDefinition {
        AgentDefinition::new(
            "code-review",
            "Reviews pull requests",
            "Review the change.",
            vec!["read_file".to_string(), "post_comment".to_string()],
            vec!["rust".to_string()],
            None,
        )
    }

    fn trigger() -> Trigger {
        Trigger::new(
            "review",
            "code-review",
            Forge::Forgejo,
            WebhookEventKind::PullRequest,
            vec!["opened".to_string()],
            vec!["acme/widget*".to_string()],
            "Review {{full_name}} #{{number}} by {{actor}}.",
            true,
        )
    }

    #[test]
    fn agent_validation_rejects_unknown_tools_and_duplicates() {
        let mut definition = agent();
        validate_agent(&definition).unwrap();

        definition.tools = vec!["shell".to_string()];
        assert!(validate_agent(&definition).is_err());

        definition.tools = vec!["read_file".to_string(), "read_file".to_string()];
        assert!(validate_agent(&definition).is_err());

        definition.tools = vec!["read_file".to_string()];
        definition.max_turns = 0;
        assert!(validate_agent(&definition).is_err());
        definition.max_turns = MAX_TURNS + 1;
        assert!(validate_agent(&definition).is_err());
    }

    #[test]
    fn names_are_lowercase_and_bounded() {
        assert!(validate_name("code-review").is_ok());
        for bad in ["", "-lead", "trail-", "Upper", "with space", "under_score"] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn skill_names_reject_consecutive_hyphens() {
        validate_skill(&Skill::new("two-words", "Two words", "Body.")).unwrap();
        let err = validate_skill(&Skill::new("two--words", "Two words", "Body.")).unwrap_err();
        assert!(matches!(err, Error::InvalidRequest(_)), "{err}");
        validate_name("two--words").unwrap();
    }

    #[test]
    fn stored_skills_list_their_rendered_skill_md() {
        let mut skill = Skill::new("demo", "Use: when \"quoted\"\nmultiline", "Body.");
        assert!(!skill.builtin);
        assert!(skill.created_at.is_some() && skill.updated_at.is_some());
        let rendered = skill.skill_md();
        assert_eq!(
            skill.files,
            vec![SkillFile {
                path: "SKILL.md".to_string(),
                size: rendered.len(),
                digest: skills::digest(rendered.as_bytes()),
            }]
        );
        assert!(skill.files[0].digest.starts_with("sha256:"));
        assert_eq!(skill.files[0].digest.len(), "sha256:".len() + 64);

        let before = skill.files[0].digest.clone();
        skill.apply(SkillPatch {
            description: None,
            body: Some("Changed.".to_string()),
        });
        assert_ne!(skill.files[0].digest, before);
        assert_eq!(skill.files[0].size, skill.skill_md().len());
    }

    #[test]
    fn trigger_validation_checks_placeholders_and_patterns() {
        let definition = trigger();
        validate_trigger(&definition).unwrap();

        let mut invalid = trigger();
        invalid.prompt = "Review {{secret}}".to_string();
        assert!(validate_trigger(&invalid).is_err());

        let mut invalid = trigger();
        invalid.repositories = vec!["acme/widgets with space".to_string()];
        assert!(validate_trigger(&invalid).is_err());

        let mut invalid = trigger();
        invalid.event = WebhookEventKind::Unsupported;
        assert!(validate_trigger(&invalid).is_err());
    }

    #[test]
    fn templates_render_event_values_and_fail_on_missing_ones() {
        let rendered = render_prompt(
            "Review {{full_name}} #{{number}} by {{actor}} ({{repository}})",
            &event(WebhookEventKind::PullRequest, "opened"),
        )
        .unwrap();
        assert_eq!(rendered, "Review acme/widgets #7 by alice (widgets)");

        let mut push = event(WebhookEventKind::Push, "");
        push.number = None;
        assert!(render_prompt("#{{number}}", &push).is_err());
    }

    #[test]
    fn repository_globs_are_case_insensitive() {
        assert!(glob_matches("acme/app-*", "acme/app-web"));
        assert!(glob_matches("ACME/*", "acme/widgets"));
        assert!(glob_matches("acme/*/x", "acme/a/x"));
        assert!(!glob_matches("acme/app-*", "acme/docs"));
        assert!(repository_matches(&[], "acme/anything"));
    }

    #[test]
    fn triggers_match_provider_event_action_and_repository() {
        let trigger = trigger();
        assert!(trigger.matches(&event(WebhookEventKind::PullRequest, "opened")));

        let mut other = event(WebhookEventKind::PullRequest, "closed");
        assert!(!trigger.matches(&other));
        other.action = "opened".to_string();
        other.repository.full_name = "acme/docs".to_string();
        assert!(!trigger.matches(&other));
    }

    #[test]
    fn run_status_round_trips() {
        for status in [
            RunStatus::Queued,
            RunStatus::Running,
            RunStatus::Succeeded,
            RunStatus::Failed,
        ] {
            assert_eq!(RunStatus::parse(status.as_str()), Some(status));
            assert_eq!(
                status.is_terminal(),
                matches!(status, RunStatus::Succeeded | RunStatus::Failed)
            );
        }
    }
}
