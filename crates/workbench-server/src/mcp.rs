use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, BufWriter};
use uuid::Uuid;
use workbench_core::{
    api, AgentDefinition, AgentPatch, Attempt, Factory, Forge, Priority, Skill, SkillPatch,
    StagePatch, ToolDefinition, Trigger, TriggerPatch, WebhookEventKind, WorkItemInput,
    WorkItemPatch,
};

/// One tool surface shared by the stdio transport, the HTTP transport, and the
/// conversational orchestrator. Framing lives in the transport, never here.
#[derive(Clone)]
pub struct Toolset {
    factory: Arc<Factory>,
}

pub type ToolResult = std::result::Result<Value, (i64, String)>;

impl Toolset {
    pub fn new(factory: Arc<Factory>) -> Self {
        Self { factory }
    }

    pub fn tools(&self) -> Value {
        tools()
    }

    /// The same inventory, typed for the chat model.
    pub fn definitions(&self) -> Vec<ToolDefinition> {
        self.tools()
            .get("tools")
            .and_then(Value::as_array)
            .map(|tools| {
                tools
                    .iter()
                    .filter_map(|tool| serde_json::from_value(tool.clone()).ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Dispatches one tool call. `Err` is a protocol-level error such as an
    /// unknown tool; invalid arguments are returned as `isError` results.
    pub async fn call(&self, name: &str, args: Value) -> ToolResult {
        let Ok(object) = arguments(&args) else {
            return Ok(tool_error("arguments must be a JSON object"));
        };

        match name {
            "create_project" => {
                if let Err(err) = only_keys(object, &["name"]) {
                    return Ok(err);
                }
                let name = match object.get("name") {
                    None => None,
                    Some(Value::String(name)) => Some(name.clone()),
                    Some(_) => return Ok(tool_error("`name` must be a string")),
                };
                match self.factory.create_project(name.as_deref()).await {
                    Ok(project) => Ok(tool_result(json!(project), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_projects" => {
                if let Err(err) = only_keys(object, &[]) {
                    return Ok(err);
                }
                match self.factory.list_projects().await {
                    Ok(projects) => Ok(tool_result(json!(projects), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_health" => {
                if let Err(err) = only_keys(object, &[]) {
                    return Ok(err);
                }
                match self.factory.counts().await {
                    Ok(counts) => Ok(tool_result(
                        json!({
                            "status": "ok",
                            "projects": counts.projects,
                            "attempts": counts.attempts,
                        }),
                        false,
                    )),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_project" => {
                if let Err(err) = only_keys(object, &["id", "slug"]) {
                    return Ok(err);
                }
                match (object.get("id"), object.get("slug")) {
                    (Some(_), Some(_)) => Ok(tool_error("provide exactly one of `id` or `slug`")),
                    (None, None) => Ok(tool_error("provide `id` or `slug`")),
                    (Some(_), None) => {
                        let id = match uuid_arg(object, "id") {
                            Ok(id) => id,
                            Err(err) => return Ok(err),
                        };
                        match self.factory.get_project(id).await {
                            Ok(project) => Ok(tool_result(json!(project), false)),
                            Err(err) => Ok(tool_error(err.to_string())),
                        }
                    }
                    (None, Some(Value::String(slug))) => {
                        match self.factory.get_project_by_slug(slug).await {
                            Ok(Some(project)) => Ok(tool_result(json!(project), false)),
                            Ok(None) => Ok(tool_error(format!("project not found: {slug}"))),
                            Err(err) => Ok(tool_error(err.to_string())),
                        }
                    }
                    (None, Some(_)) => Ok(tool_error("`slug` must be a string")),
                }
            }
            "update_project" => {
                if let Err(err) = only_keys(object, &["id", "name"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let Some(name) = object
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                else {
                    return Ok(tool_error("`name` must be a non-empty string"));
                };
                match self.factory.rename_project(id, name).await {
                    Ok(project) => Ok(tool_result(json!(project), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "delete_project" => {
                if let Err(err) = only_keys(object, &["id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.delete_project(id).await {
                    Ok(project) => Ok(tool_result(json!(project), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "submit_attempt" => {
                if let Err(err) = only_keys(object, &["project_id", "prompt"]) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let Some(prompt) = object
                    .get("prompt")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|prompt| !prompt.is_empty())
                else {
                    return Ok(tool_error("`prompt` must be a non-empty string"));
                };
                match self.factory.submit_attempt(project_id, prompt).await {
                    Ok(attempt) => Ok(tool_result(json!(attempt), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_attempts" => {
                if let Err(err) = only_keys(object, &["id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.list_attempts(id).await {
                    Ok(attempts) => Ok(tool_result(json!(attempts), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_attempt" => {
                if let Err(err) = only_keys(object, &["id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.get_attempt(id).await {
                    Ok(attempt) => Ok(tool_result(json!(attempt), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_deliveries" => {
                if let Err(err) = only_keys(object, &[]) {
                    return Ok(err);
                }
                match self.factory.list_deliveries().await {
                    Ok(deliveries) => Ok(tool_result(json!(deliveries), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_delivery" => {
                if let Err(err) = only_keys(object, &["id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.get_delivery(id).await {
                    Ok(delivery) => Ok(tool_result(json!(delivery), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_agents" => {
                if let Err(err) = only_keys(object, &[]) {
                    return Ok(err);
                }
                match self.factory.list_agents().await {
                    Ok(agents) => Ok(tool_result(json!(agents), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "create_agent" => {
                if let Err(err) = only_keys(
                    object,
                    &[
                        "name",
                        "description",
                        "system_prompt",
                        "tools",
                        "skills",
                        "max_turns",
                    ],
                ) {
                    return Ok(err);
                }
                let agent = match agent_from_args(object) {
                    Ok(agent) => agent,
                    Err(err) => return Ok(err),
                };
                match self.factory.create_agent(agent).await {
                    Ok(agent) => Ok(tool_result(json!(agent), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_agent" => {
                if let Err(err) = only_keys(object, &["name"]) {
                    return Ok(err);
                }
                let name = match required_string(object, "name") {
                    Ok(name) => name,
                    Err(err) => return Ok(err),
                };
                match self.factory.get_agent(&name).await {
                    Ok(agent) => Ok(tool_result(json!(agent), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "update_agent" => {
                if let Err(err) = only_keys(
                    object,
                    &[
                        "name",
                        "description",
                        "system_prompt",
                        "tools",
                        "skills",
                        "max_turns",
                    ],
                ) {
                    return Ok(err);
                }
                let name = match required_string(object, "name") {
                    Ok(name) => name,
                    Err(err) => return Ok(err),
                };
                let patch = match agent_patch(object) {
                    Ok(patch) => patch,
                    Err(err) => return Ok(err),
                };
                match self.factory.update_agent(&name, patch).await {
                    Ok(agent) => Ok(tool_result(json!(agent), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "delete_agent" => {
                if let Err(err) = only_keys(object, &["name"]) {
                    return Ok(err);
                }
                let name = match required_string(object, "name") {
                    Ok(name) => name,
                    Err(err) => return Ok(err),
                };
                match self.factory.delete_agent(&name).await {
                    Ok(agent) => Ok(tool_result(json!(agent), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_skills" => {
                if let Err(err) = only_keys(object, &[]) {
                    return Ok(err);
                }
                match self.factory.list_skills().await {
                    Ok(skills) => Ok(tool_result(json!(skills), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "create_skill" => {
                if let Err(err) = only_keys(object, &["name", "description", "body"]) {
                    return Ok(err);
                }
                let name = match required_string(object, "name") {
                    Ok(name) => name,
                    Err(err) => return Ok(err),
                };
                let description = match required_string(object, "description") {
                    Ok(value) => value,
                    Err(err) => return Ok(err),
                };
                let body = match required_string(object, "body") {
                    Ok(value) => value,
                    Err(err) => return Ok(err),
                };
                match self
                    .factory
                    .create_skill(Skill::new(name, description, body))
                    .await
                {
                    Ok(skill) => Ok(tool_result(json!(skill), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_skill" => {
                if let Err(err) = only_keys(object, &["name"]) {
                    return Ok(err);
                }
                let name = match required_string(object, "name") {
                    Ok(name) => name,
                    Err(err) => return Ok(err),
                };
                match self.factory.get_skill(&name).await {
                    Ok(skill) => Ok(tool_result(json!(skill), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "update_skill" => {
                if let Err(err) = only_keys(object, &["name", "description", "body"]) {
                    return Ok(err);
                }
                let name = match required_string(object, "name") {
                    Ok(name) => name,
                    Err(err) => return Ok(err),
                };
                let patch = match skill_patch(object) {
                    Ok(patch) => patch,
                    Err(err) => return Ok(err),
                };
                match self.factory.update_skill(&name, patch).await {
                    Ok(skill) => Ok(tool_result(json!(skill), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "delete_skill" => {
                if let Err(err) = only_keys(object, &["name"]) {
                    return Ok(err);
                }
                let name = match required_string(object, "name") {
                    Ok(name) => name,
                    Err(err) => return Ok(err),
                };
                match self.factory.delete_skill(&name).await {
                    Ok(skill) => Ok(tool_result(json!(skill), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_triggers" => {
                if let Err(err) = only_keys(object, &[]) {
                    return Ok(err);
                }
                match self.factory.list_triggers().await {
                    Ok(triggers) => Ok(tool_result(json!(triggers), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "create_trigger" => {
                if let Err(err) = only_keys(
                    object,
                    &[
                        "name",
                        "agent",
                        "provider",
                        "event",
                        "actions",
                        "repositories",
                        "prompt",
                        "enabled",
                    ],
                ) {
                    return Ok(err);
                }
                let trigger = match trigger_from_args(object) {
                    Ok(trigger) => trigger,
                    Err(err) => return Ok(err),
                };
                match self.factory.create_trigger(trigger).await {
                    Ok(trigger) => Ok(tool_result(json!(trigger), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_trigger" => {
                if let Err(err) = only_keys(object, &["id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.get_trigger(id).await {
                    Ok(trigger) => Ok(tool_result(json!(trigger), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "update_trigger" => {
                if let Err(err) = only_keys(
                    object,
                    &[
                        "id",
                        "name",
                        "agent",
                        "provider",
                        "event",
                        "actions",
                        "repositories",
                        "prompt",
                        "enabled",
                    ],
                ) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let patch = match trigger_patch(object) {
                    Ok(patch) => patch,
                    Err(err) => return Ok(err),
                };
                match self.factory.update_trigger(id, patch).await {
                    Ok(trigger) => Ok(tool_result(json!(trigger), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "delete_trigger" => {
                if let Err(err) = only_keys(object, &["id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.delete_trigger(id).await {
                    Ok(trigger) => Ok(tool_result(json!(trigger), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_runs" => {
                if let Err(err) = only_keys(object, &[]) {
                    return Ok(err);
                }
                match self.factory.list_runs().await {
                    Ok(runs) => Ok(tool_result(json!(runs), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_run" => {
                if let Err(err) = only_keys(object, &["id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.get_run(id).await {
                    Ok(run) => Ok(tool_result(json!(run), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "wait_for_attempt" => {
                if let Err(err) = only_keys(object, &["id", "timeout_ms"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let timeout_ms = match object.get("timeout_ms") {
                    None => 60_000,
                    Some(Value::Number(number)) => match number.as_i64() {
                        Some(value) => value.clamp(0, 300_000) as u64,
                        None => return Ok(tool_error("`timeout_ms` must be an integer")),
                    },
                    Some(_) => return Ok(tool_error("`timeout_ms` must be an integer")),
                };
                match self.wait_for_attempt(id, timeout_ms).await {
                    Ok(attempt) => Ok(tool_result(json!(attempt), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_overview" => {
                if let Err(err) = only_keys(object, &[]) {
                    return Ok(err);
                }
                match self.factory.overview().await {
                    Ok(overview) => Ok(tool_result(json!(overview), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_board" => {
                if let Err(err) = only_keys(object, &["id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.board(id).await {
                    Ok(board) => Ok(tool_result(json!(board), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "create_stage" => {
                if let Err(err) = only_keys(
                    object,
                    &[
                        "project_id",
                        "name",
                        "auto_start",
                        "on_success_stage_id",
                        "max_retries",
                        "position",
                    ],
                ) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let Some(name) = object
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                else {
                    return Ok(tool_error("`name` must be a non-empty string"));
                };
                let auto_start = match object.get("auto_start") {
                    None => false,
                    Some(Value::Bool(value)) => *value,
                    Some(_) => return Ok(tool_error("`auto_start` must be a boolean")),
                };
                let on_success_stage_id = match object.get("on_success_stage_id") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(raw)) => match Uuid::parse_str(raw) {
                        Ok(id) => Some(id),
                        Err(_) => return Ok(tool_error("`on_success_stage_id` must be a UUID")),
                    },
                    Some(_) => {
                        return Ok(tool_error("`on_success_stage_id` must be a UUID or null"))
                    }
                };
                let max_retries = match int_arg(object, "max_retries") {
                    Ok(Some(value)) => value,
                    Ok(None) => 3,
                    Err(err) => return Ok(err),
                };
                let position = match int_arg(object, "position") {
                    Ok(value) => value,
                    Err(err) => return Ok(err),
                };
                match self
                    .factory
                    .create_stage(
                        project_id,
                        name,
                        auto_start,
                        on_success_stage_id,
                        max_retries,
                        position,
                    )
                    .await
                {
                    Ok(stage) => Ok(tool_result(json!(stage), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "update_stage" => {
                if let Err(err) = only_keys(
                    object,
                    &[
                        "project_id",
                        "stage_id",
                        "name",
                        "position",
                        "auto_start",
                        "on_success_stage_id",
                        "max_retries",
                    ],
                ) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let stage_id = match uuid_arg(object, "stage_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let name = match object.get("name") {
                    None => None,
                    Some(Value::String(value)) if !value.trim().is_empty() => Some(value.clone()),
                    Some(_) => return Ok(tool_error("`name` must be a non-empty string")),
                };
                let auto_start = match object.get("auto_start") {
                    None => None,
                    Some(Value::Bool(value)) => Some(*value),
                    Some(_) => return Ok(tool_error("`auto_start` must be a boolean")),
                };
                let on_success_stage_id = match object.get("on_success_stage_id") {
                    None => None,
                    Some(Value::Null) => Some(None),
                    Some(Value::String(raw)) => match Uuid::parse_str(raw) {
                        Ok(id) => Some(Some(id)),
                        Err(_) => return Ok(tool_error("`on_success_stage_id` must be a UUID")),
                    },
                    Some(_) => {
                        return Ok(tool_error("`on_success_stage_id` must be a UUID or null"))
                    }
                };
                let position = match int_arg(object, "position") {
                    Ok(value) => value,
                    Err(err) => return Ok(err),
                };
                let max_retries = match int_arg(object, "max_retries") {
                    Ok(value) => value,
                    Err(err) => return Ok(err),
                };
                match self
                    .factory
                    .update_stage(
                        project_id,
                        stage_id,
                        StagePatch {
                            name,
                            position,
                            auto_start,
                            on_success_stage_id,
                            max_retries,
                        },
                    )
                    .await
                {
                    Ok(stage) => Ok(tool_result(json!(stage), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "delete_stage" => {
                if let Err(err) = only_keys(object, &["project_id", "stage_id"]) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let stage_id = match uuid_arg(object, "stage_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.delete_stage(project_id, stage_id).await {
                    Ok(()) => Ok(tool_result(json!({ "deleted": true }), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "create_work_item" => {
                if let Err(err) = only_keys(
                    object,
                    &[
                        "project_id",
                        "board_stage_id",
                        "title",
                        "description",
                        "priority",
                        "labels",
                        "assignee",
                        "position",
                    ],
                ) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let board_stage_id = match uuid_arg(object, "board_stage_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let Some(title) = object
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
                else {
                    return Ok(tool_error("`title` must be a non-empty string"));
                };
                let description = match object.get("description") {
                    None => String::new(),
                    Some(Value::String(value)) => value.trim().to_string(),
                    Some(_) => return Ok(tool_error("`description` must be a string")),
                };
                let priority = match priority_arg(object) {
                    Ok(priority) => priority,
                    Err(err) => return Ok(err),
                };
                let labels = match labels_arg(object) {
                    Ok(labels) => labels,
                    Err(err) => return Ok(err),
                };
                let assignee = match object.get("assignee") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(value)) => Some(value.clone()),
                    Some(_) => return Ok(tool_error("`assignee` must be a string or null")),
                };
                let position = match int_arg(object, "position") {
                    Ok(value) => value,
                    Err(err) => return Ok(err),
                };
                match self
                    .factory
                    .create_work_item(
                        project_id,
                        WorkItemInput {
                            board_stage_id,
                            title: title.to_string(),
                            description,
                            priority,
                            labels,
                            assignee,
                            position,
                        },
                    )
                    .await
                {
                    Ok(item) => Ok(tool_result(json!(item), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_work_item" => {
                if let Err(err) = only_keys(object, &["project_id", "item_id"]) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let item_id = match uuid_arg(object, "item_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.work_item(project_id, item_id).await {
                    Ok(item) => Ok(tool_result(json!(item), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "update_work_item" => {
                if let Err(err) = only_keys(
                    object,
                    &[
                        "project_id",
                        "item_id",
                        "title",
                        "description",
                        "priority",
                        "labels",
                        "assignee",
                    ],
                ) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let item_id = match uuid_arg(object, "item_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let title = match object.get("title") {
                    None => None,
                    Some(Value::String(value)) if !value.trim().is_empty() => Some(value.clone()),
                    Some(_) => return Ok(tool_error("`title` must be a non-empty string")),
                };
                let description = match object.get("description") {
                    None => None,
                    Some(Value::String(value)) => Some(value.clone()),
                    Some(_) => return Ok(tool_error("`description` must be a string")),
                };
                let priority = match object.get("priority") {
                    None => None,
                    Some(Value::String(raw)) => match Priority::parse(raw) {
                        Some(priority) => Some(priority),
                        None => return Ok(tool_error("`priority` is invalid")),
                    },
                    Some(_) => return Ok(tool_error("`priority` must be a string")),
                };
                let labels = if object.contains_key("labels") {
                    match labels_arg(object) {
                        Ok(labels) => Some(labels),
                        Err(err) => return Ok(err),
                    }
                } else {
                    None
                };
                let assignee = if object.contains_key("assignee") {
                    match object.get("assignee") {
                        Some(Value::Null) => Some(None),
                        Some(Value::String(value)) => Some(Some(value.clone())),
                        _ => return Ok(tool_error("`assignee` must be a string or null")),
                    }
                } else {
                    None
                };
                match self
                    .factory
                    .update_work_item(
                        project_id,
                        item_id,
                        WorkItemPatch {
                            title,
                            description,
                            priority,
                            labels,
                            assignee,
                        },
                    )
                    .await
                {
                    Ok(item) => Ok(tool_result(json!(item), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "move_work_item" => {
                if let Err(err) = only_keys(
                    object,
                    &["project_id", "item_id", "board_stage_id", "position"],
                ) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let item_id = match uuid_arg(object, "item_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let board_stage_id = match uuid_arg(object, "board_stage_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let position = match int_arg(object, "position") {
                    Ok(value) => value,
                    Err(err) => return Ok(err),
                };
                match self
                    .factory
                    .move_work_item(project_id, item_id, board_stage_id, position)
                    .await
                {
                    Ok(item) => Ok(tool_result(json!(item), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "delete_work_item" => {
                if let Err(err) = only_keys(object, &["project_id", "item_id"]) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let item_id = match uuid_arg(object, "item_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.delete_work_item(project_id, item_id).await {
                    Ok(()) => Ok(tool_result(json!({ "deleted": true }), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "start_work_item" => {
                if let Err(err) = only_keys(object, &["project_id", "item_id"]) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let item_id = match uuid_arg(object, "item_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.start_work_item(project_id, item_id).await {
                    Ok(attempt) => Ok(tool_result(json!(attempt), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            other => Err((-32602, format!("unknown tool: {other}"))),
        }
    }

    /// Long-polls until the attempt is terminal or `timeout_ms` elapses,
    /// whichever comes first. A timeout is not an error.
    async fn wait_for_attempt(&self, id: Uuid, timeout_ms: u64) -> workbench_core::Result<Attempt> {
        let timeout = Duration::from_millis(timeout_ms);
        let started = Instant::now();
        loop {
            let attempt = self.factory.get_attempt(id).await?;
            if attempt.stage.is_terminal() {
                return Ok(attempt);
            }
            let elapsed = started.elapsed();
            if elapsed >= timeout {
                return Ok(attempt);
            }
            let remaining = timeout - elapsed;
            tokio::time::sleep(remaining.min(Duration::from_millis(250))).await;
        }
    }

    pub async fn handle_message(&self, message: Value) -> Option<Value> {
        // Notifications carry no id and must not be answered.
        let id = message.get("id").cloned()?;
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();

        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "workbench",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": "Call create_project (or find an existing project with list_projects or get_project by id or slug), then submit_attempt, then wait_for_attempt until the attempt is terminal, and report the deployment URL. Rename with update_project and retire a project with delete_project."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(self.tools()),
            "tools/call" => {
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or((-32602, "missing tool name".to_string()));
                match name {
                    Ok(name) => {
                        let args = params
                            .get("arguments")
                            .cloned()
                            .unwrap_or_else(|| json!({}));
                        self.call(name, args).await
                    }
                    Err(err) => Err(err),
                }
            }
            _ => Err((-32601, format!("method not found: {method}"))),
        };

        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => error_response(id, code, &message),
        })
    }

    pub async fn handle_line(&self, line: &str) -> Option<Value> {
        match serde_json::from_str::<Value>(line) {
            Ok(message) => self.handle_message(message).await,
            Err(_) => Some(error_response(
                Value::Null,
                -32700,
                "parse error: expected a JSON-RPC message",
            )),
        }
    }
}

/// MCP stdio transport: one JSON-RPC message per line, responses on stdout,
/// logs on stderr. Any MCP client can drive the factory through these tools.
pub async fn serve_stdio(factory: Arc<Factory>) -> anyhow::Result<()> {
    let toolset = Toolset::new(factory);
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = BufWriter::new(tokio::io::stdout());

    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(response) = toolset.handle_line(&line).await {
            let mut bytes = serde_json::to_vec(&response)?;
            bytes.push(b'\n');
            out.write_all(&bytes).await?;
            out.flush().await?;
        }
    }
    Ok(())
}

pub async fn handle_line(factory: &Arc<Factory>, line: &str) -> Option<Value> {
    Toolset::new(Arc::clone(factory)).handle_line(line).await
}

pub async fn handle_message(factory: &Arc<Factory>, message: Value) -> Option<Value> {
    Toolset::new(Arc::clone(factory))
        .handle_message(message)
        .await
}

fn required_string(object: &Map<String, Value>, key: &str) -> std::result::Result<String, Value> {
    match object.get(key) {
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value.clone()),
        _ => Err(tool_error(format!("`{key}` must be a non-empty string"))),
    }
}

fn optional_string(
    object: &Map<String, Value>,
    key: &str,
) -> std::result::Result<Option<String>, Value> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value.clone())),
        Some(_) => Err(tool_error(format!("`{key}` must be a non-empty string"))),
    }
}

fn string_list(object: &Map<String, Value>, key: &str) -> std::result::Result<Vec<String>, Value> {
    match object.get(key) {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| tool_error(format!("`{key}` must contain strings")))
            })
            .collect(),
        Some(_) => Err(tool_error(format!("`{key}` must be an array"))),
    }
}

fn optional_string_list(
    object: &Map<String, Value>,
    key: &str,
) -> std::result::Result<Option<Vec<String>>, Value> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Array(_)) => string_list(object, key).map(Some),
        Some(_) => Err(tool_error(format!("`{key}` must be an array"))),
    }
}

fn optional_u8(object: &Map<String, Value>, key: &str) -> std::result::Result<Option<u8>, Value> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Number(number)) => number
            .as_u64()
            .and_then(|value| u8::try_from(value).ok())
            .map(Some)
            .ok_or_else(|| tool_error(format!("`{key}` must be an integer"))),
        Some(_) => Err(tool_error(format!("`{key}` must be an integer"))),
    }
}

fn optional_bool(
    object: &Map<String, Value>,
    key: &str,
) -> std::result::Result<Option<bool>, Value> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(tool_error(format!("`{key}` must be a boolean"))),
    }
}

fn forge_arg(value: &str) -> std::result::Result<Forge, Value> {
    Forge::parse(value).ok_or_else(|| tool_error(format!("unknown provider `{value}`")))
}

fn event_arg(value: &str) -> std::result::Result<WebhookEventKind, Value> {
    WebhookEventKind::parse(value).ok_or_else(|| tool_error(format!("unknown event `{value}`")))
}

fn agent_from_args(object: &Map<String, Value>) -> std::result::Result<AgentDefinition, Value> {
    Ok(AgentDefinition::new(
        required_string(object, "name")?,
        required_string(object, "description")?,
        required_string(object, "system_prompt")?,
        string_list(object, "tools")?,
        string_list(object, "skills")?,
        optional_u8(object, "max_turns")?,
    ))
}

fn agent_patch(object: &Map<String, Value>) -> std::result::Result<AgentPatch, Value> {
    Ok(AgentPatch {
        description: optional_string(object, "description")?,
        system_prompt: optional_string(object, "system_prompt")?,
        tools: optional_string_list(object, "tools")?,
        skills: optional_string_list(object, "skills")?,
        max_turns: optional_u8(object, "max_turns")?,
    })
}

fn skill_patch(object: &Map<String, Value>) -> std::result::Result<SkillPatch, Value> {
    Ok(SkillPatch {
        description: optional_string(object, "description")?,
        body: optional_string(object, "body")?,
    })
}

fn trigger_from_args(object: &Map<String, Value>) -> std::result::Result<Trigger, Value> {
    let provider = forge_arg(&required_string(object, "provider")?)?;
    let event = event_arg(&required_string(object, "event")?)?;
    Ok(Trigger::new(
        required_string(object, "name")?,
        required_string(object, "agent")?,
        provider,
        event,
        string_list(object, "actions")?,
        string_list(object, "repositories")?,
        required_string(object, "prompt")?,
        optional_bool(object, "enabled")?.unwrap_or(true),
    ))
}

fn trigger_patch(object: &Map<String, Value>) -> std::result::Result<TriggerPatch, Value> {
    let provider = optional_string(object, "provider")?
        .as_deref()
        .map(forge_arg)
        .transpose()?;
    let event = optional_string(object, "event")?
        .as_deref()
        .map(event_arg)
        .transpose()?;
    Ok(TriggerPatch {
        name: optional_string(object, "name")?,
        agent: optional_string(object, "agent")?,
        provider,
        event,
        actions: optional_string_list(object, "actions")?,
        repositories: optional_string_list(object, "repositories")?,
        prompt: optional_string(object, "prompt")?,
        enabled: optional_bool(object, "enabled")?,
    })
}

fn arguments(args: &Value) -> std::result::Result<&Map<String, Value>, ()> {
    args.as_object().ok_or(())
}

/// Rejects properties outside the tool's declared schema.
fn only_keys(object: &Map<String, Value>, allowed: &[&str]) -> std::result::Result<(), Value> {
    match object.keys().find(|key| !allowed.contains(&key.as_str())) {
        Some(unknown) => Err(tool_error(format!("unexpected argument `{unknown}`"))),
        None => Ok(()),
    }
}

fn uuid_arg(object: &Map<String, Value>, key: &str) -> std::result::Result<Uuid, Value> {
    let Some(raw) = object.get(key).and_then(Value::as_str) else {
        return Err(tool_error(format!("`{key}` must be a UUID string")));
    };
    Uuid::parse_str(raw).map_err(|_| tool_error(format!("`{key}` must be a UUID")))
}

fn int_arg(object: &Map<String, Value>, key: &str) -> std::result::Result<Option<i32>, Value> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Number(number)) => number
            .as_i64()
            .filter(|value| (0..=i32::MAX as i64).contains(value))
            .map(|value| Some(value as i32))
            .ok_or_else(|| tool_error(format!("`{key}` must be a non-negative integer"))),
        Some(_) => Err(tool_error(format!(
            "`{key}` must be a non-negative integer"
        ))),
    }
}

fn priority_arg(object: &Map<String, Value>) -> std::result::Result<Priority, Value> {
    match object.get("priority") {
        None => Ok(Priority::Normal),
        Some(Value::String(raw)) => {
            Priority::parse(raw).ok_or_else(|| tool_error("`priority` is invalid"))
        }
        Some(_) => Err(tool_error("`priority` must be a string")),
    }
}

fn labels_arg(object: &Map<String, Value>) -> std::result::Result<Vec<String>, Value> {
    match object.get("labels") {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| tool_error("`labels` must be strings"))
            })
            .collect(),
        Some(_) => Err(tool_error("`labels` must be an array")),
    }
}

/// Successful results carry the JSON as text (for clients that only read
/// text) and as `structuredContent` (for typed clients). MCP requires
/// `structuredContent` to be an object, so array results are wrapped.
fn tool_result(value: Value, is_error: bool) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string());
    if is_error {
        return json!({
            "content": [{ "type": "text", "text": text }],
            "isError": true,
        });
    }
    let structured = match value {
        Value::Object(_) => value,
        other => json!({ "items": other }),
    };
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": structured,
        "isError": false,
    })
}

fn tool_error(message: impl Into<String>) -> Value {
    tool_result(json!({ "error": message.into() }), true)
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
}

fn annotations(read_only: bool) -> Value {
    json!({
        "readOnlyHint": read_only,
        "destructiveHint": false,
        "openWorldHint": false,
    })
}

fn tools() -> Value {
    let mut inventory = api::mcp_tools();
    let wait = json!({
        "name": "wait_for_attempt",
        "description": "Wait for an attempt to finish. Returns its latest state when it reaches a terminal stage or the timeout elapses; a timeout is not an error.",
        "annotations": annotations(true),
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "Attempt UUID returned by submit_attempt." },
                "timeout_ms": { "type": "integer", "minimum": 0, "maximum": 300000, "description": "Maximum wait in milliseconds; defaults to 60000." }
            },
            "required": ["id"],
            "additionalProperties": false
        }
    });
    if let Some(list) = inventory.get_mut("tools").and_then(Value::as_array_mut) {
        list.push(wait);
    }
    inventory
}
