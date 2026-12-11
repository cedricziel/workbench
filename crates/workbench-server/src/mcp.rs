use crate::build_info::BuildInfo;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::service::RequestContext;
use rmcp::task_manager::{TaskExit, TaskManager, TaskOptions};
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::tower::{
    StreamableHttpServerConfig, StreamableHttpService,
};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{json, Map, Value};
use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;
use workbench_core::{
    api, Actor, AgentDefinition, AgentPatch, Attempt, Factory, Forge, Priority, Role, Skill,
    SkillPatch, StagePatch, ToolDefinition, Trigger, TriggerPatch, WebhookEventKind, WorkItemInput,
    WorkItemPatch,
};

/// One tool surface shared by the stdio transport, the HTTP transport, and the
/// conversational orchestrator. Framing lives in the transport, never here.
#[derive(Clone)]
pub struct Toolset {
    factory: Arc<Factory>,
    actor: Actor,
}

pub type ToolResult = std::result::Result<Value, (i64, String)>;

impl Toolset {
    pub fn new(factory: Arc<Factory>) -> Self {
        Self::with_actor(factory, Actor::local())
    }

    pub fn with_actor(factory: Arc<Factory>, actor: Actor) -> Self {
        Self { factory, actor }
    }

    pub fn actor(&self) -> &Actor {
        &self.actor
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
        if !api::OPERATIONS
            .iter()
            .any(|operation| operation.mcp.as_ref().is_some_and(|tool| tool.name == name))
        {
            return Err((-32602, format!("unknown tool: {name}")));
        }
        let project_id = args.get("project_id").and_then(Value::as_str).or_else(|| {
            matches!(name, "get_board" | "list_attempts")
                .then(|| args.get("id").and_then(Value::as_str))
                .flatten()
        });
        let project_item_id = (matches!(name, "update_project" | "delete_project"))
            .then(|| args.get("id").and_then(Value::as_str))
            .flatten();
        if let Some(raw_id) = project_id.or(project_item_id) {
            let Ok(id) = Uuid::parse_str(raw_id) else {
                return Ok(tool_error("invalid project UUID"));
            };
            if self
                .factory
                .get_project_for_subject(id, &self.actor.subject)
                .await
                .is_err()
            {
                return Ok(tool_error(format!("project not found: {id}")));
            }
        }
        if matches!(name, "get_attempt" | "wait_for_attempt") {
            if let Some(raw_id) = args.get("id").and_then(Value::as_str) {
                let Ok(id) = Uuid::parse_str(raw_id) else {
                    return Ok(tool_error("invalid attempt UUID"));
                };
                if self
                    .factory
                    .get_attempt_for_subject(id, &self.actor.subject)
                    .await
                    .is_err()
                {
                    return Ok(tool_error(format!("attempt not found: {id}")));
                }
            }
        }
        let public = self.factory.public();
        match self.dispatch(name, args).await {
            Ok(mut value) => {
                public.scrub_value(&mut value);
                Ok(value)
            }
            Err((code, message)) => Err((code, public.scrub(&message))),
        }
    }

    async fn dispatch(&self, name: &str, args: Value) -> ToolResult {
        let Ok(object) = arguments(&args) else {
            return Ok(tool_error("arguments must be a JSON object"));
        };

        match name {
            "create_org" => {
                if let Err(err) = only_keys(object, &["name"]) {
                    return Ok(err);
                }
                let name = match object.get("name") {
                    None => None,
                    Some(Value::String(value)) => Some(value.as_str()),
                    Some(_) => return Ok(tool_error("`name` must be a string")),
                };
                match self
                    .factory
                    .create_org(name, &self.actor.subject, &self.actor.username)
                    .await
                {
                    Ok(org) => Ok(tool_result(json!(org), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_orgs" => {
                if let Err(err) = only_keys(object, &[]) {
                    return Ok(err);
                }
                match self.factory.list_orgs(&self.actor.subject).await {
                    Ok(orgs) => Ok(tool_result(json!(orgs), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_org" => {
                if let Err(err) = only_keys(object, &["org_id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "org_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.get_org(id, &self.actor.subject).await {
                    Ok(Some(org)) => Ok(tool_result(json!(org), false)),
                    Ok(None) => Ok(tool_error(format!("org not found: {id}"))),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "update_org" => {
                if let Err(err) = only_keys(object, &["org_id", "name"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "org_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let name = match required_string(object, "name") {
                    Ok(name) => name,
                    Err(err) => return Ok(err),
                };
                match self
                    .factory
                    .rename_org(id, &self.actor.subject, &name)
                    .await
                {
                    Ok(Some(org)) => Ok(tool_result(json!(org), false)),
                    Ok(None) => Ok(tool_error(format!("org not found: {id}"))),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "delete_org" => {
                if let Err(err) = only_keys(object, &["org_id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "org_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.soft_delete_org(id, &self.actor.subject).await {
                    Ok(true) => Ok(tool_result(json!({"deleted": true}), false)),
                    Ok(false) => Ok(tool_error(format!("org not found: {id}"))),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_members" => {
                if let Err(err) = only_keys(object, &["org_id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "org_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.list_memberships(id, &self.actor.subject).await {
                    Ok(members) => Ok(tool_result(json!(members), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "update_member" => {
                if let Err(err) = only_keys(object, &["org_id", "subject", "role"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "org_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let subject = match required_string(object, "subject") {
                    Ok(value) => value,
                    Err(err) => return Ok(err),
                };
                let role = match required_string(object, "role")
                    .ok()
                    .and_then(|value| Role::parse(&value))
                {
                    Some(role) => role,
                    None => return Ok(tool_error("`role` must be owner, admin, or member")),
                };
                match self
                    .factory
                    .change_membership_role(id, &self.actor.subject, &subject, role)
                    .await
                {
                    Ok(Some(member)) => Ok(tool_result(json!(member), false)),
                    Ok(None) => Ok(tool_error(format!("member not found: {subject}"))),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "remove_member" => {
                if let Err(err) = only_keys(object, &["org_id", "subject"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "org_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let subject = match required_string(object, "subject") {
                    Ok(value) => value,
                    Err(err) => return Ok(err),
                };
                match self
                    .factory
                    .remove_membership(id, &self.actor.subject, &subject)
                    .await
                {
                    Ok(true) => Ok(tool_result(json!({"deleted": true}), false)),
                    Ok(false) => Ok(tool_error(format!("member not found: {subject}"))),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "create_project" => {
                if let Err(err) = only_keys(object, &["org_id", "name", "repository_url"]) {
                    return Ok(err);
                }
                let org_id = match uuid_arg(object, "org_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let name = match object.get("name") {
                    None => None,
                    Some(Value::String(name)) => Some(name.clone()),
                    Some(_) => return Ok(tool_error("`name` must be a string")),
                };
                let repository_url = match object.get("repository_url") {
                    None => None,
                    Some(Value::String(url)) => Some(url.clone()),
                    Some(_) => return Ok(tool_error("`repository_url` must be a string")),
                };
                let created = match repository_url.as_deref() {
                    Some(url) => {
                        self.factory
                            .create_project_from_repository(
                                org_id,
                                &self.actor.subject,
                                name.as_deref(),
                                url,
                            )
                            .await
                    }
                    None => {
                        self.factory
                            .create_project(org_id, &self.actor.subject, name.as_deref())
                            .await
                    }
                };
                match created {
                    Ok(project) => Ok(tool_result(
                        json!(self.factory.public().project(&project)),
                        false,
                    )),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_projects" => {
                if let Err(err) = only_keys(object, &["org_id"]) {
                    return Ok(err);
                }
                let org_id = match uuid_arg(object, "org_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self
                    .factory
                    .list_projects_in_org(org_id, &self.actor.subject)
                    .await
                {
                    Ok(projects) => Ok(tool_result(
                        json!(self.factory.public().projects(&projects)),
                        false,
                    )),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_health" => {
                if let Err(err) = only_keys(object, &[]) {
                    return Ok(err);
                }
                match self.factory.counts().await {
                    Ok(counts) => Ok(tool_result(BuildInfo::CURRENT.health(counts), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_project" => {
                if let Err(err) = only_keys(object, &["id", "org_id", "slug"]) {
                    return Ok(err);
                }
                match (object.get("id"), object.get("org_id"), object.get("slug")) {
                    (Some(_), Some(_), _) | (Some(_), _, Some(_)) => {
                        Ok(tool_error("provide `id` or `org_id` with `slug`, not both"))
                    }
                    (None, None, None) => Ok(tool_error("provide `id` or `org_id` with `slug`")),
                    (Some(_), None, None) => {
                        let id = match uuid_arg(object, "id") {
                            Ok(id) => id,
                            Err(err) => return Ok(err),
                        };
                        match self
                            .factory
                            .get_project_for_subject(id, &self.actor.subject)
                            .await
                        {
                            Ok(project) => Ok(tool_result(
                                json!(self.factory.public().project(&project)),
                                false,
                            )),
                            Err(err) => Ok(tool_error(err.to_string())),
                        }
                    }
                    (None, Some(_), Some(Value::String(slug))) => {
                        let org_id = match uuid_arg(object, "org_id") {
                            Ok(id) => id,
                            Err(err) => return Ok(err),
                        };
                        match self
                            .factory
                            .get_project_by_org_slug(org_id, &self.actor.subject, slug)
                            .await
                        {
                            Ok(project) => Ok(tool_result(
                                json!(self.factory.public().project(&project)),
                                false,
                            )),
                            Err(err) => Ok(tool_error(err.to_string())),
                        }
                    }
                    (None, Some(_), Some(_)) => Ok(tool_error("`slug` must be a string")),
                    (None, Some(_), None) => Ok(tool_error("`org_id` requires `slug`")),
                    (None, None, Some(_)) => Ok(tool_error("`slug` requires `org_id`")),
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
                    Ok(project) => Ok(tool_result(
                        json!(self.factory.public().project(&project)),
                        false,
                    )),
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
                    Ok(project) => Ok(tool_result(
                        json!(self.factory.public().project(&project)),
                        false,
                    )),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_decision_inbox" => {
                if let Err(err) = only_keys(object, &["org_id"]) {
                    return Ok(err);
                }
                let org_id = match uuid_arg(object, "org_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self
                    .factory
                    .decision_inbox(org_id, &self.actor.subject, false)
                    .await
                {
                    Ok(inbox) => Ok(tool_result(json!(inbox), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_decision_history" => {
                if let Err(err) = only_keys(object, &["org_id", "decision_id"]) {
                    return Ok(err);
                }
                let org_id = match uuid_arg(object, "org_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let decision_id = match uuid_arg(object, "decision_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self
                    .factory
                    .decision_history(org_id, &self.actor.subject, decision_id)
                    .await
                {
                    Ok(history) => Ok(tool_result(json!(history), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_workflow_gates" => {
                if let Err(err) = only_keys(object, &["project_id"]) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self
                    .factory
                    .workflow_settings_for_subject(project_id, &self.actor.subject)
                    .await
                {
                    Ok(settings) => Ok(tool_result(json!(settings), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_discovery" => {
                if let Err(err) = only_keys(object, &["project_id"]) {
                    return Ok(err);
                }
                let project = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let (view, digest) =
                    match crate::discovery::discovery_view(&self.factory, project).await {
                        Ok(result) => result,
                        Err(err) => return Ok(tool_error(err.to_string())),
                    };
                Ok(tool_result(
                    json!({
                        "roster": view.roster,
                        "stories": view.stories,
                        "jobs": view.jobs,
                        "digest": digest,
                        "newest_revision": view.newest_revision,
                        "newest_approved_revision": view.newest_approved_revision,
                    }),
                    false,
                ))
            }
            "search_personas" => {
                if let Err(err) = only_keys(
                    object,
                    &["project_id", "query", "limit", "include_archived"],
                ) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let project = match self.factory.get_project(project_id).await {
                    Ok(project) => project,
                    Err(_) => return Ok(tool_error(format!("project not found: {project_id}"))),
                };
                let query = match object.get("query") {
                    None => None,
                    Some(Value::String(query)) => Some(query.as_str()),
                    Some(_) => return Ok(tool_error("`query` must be a string")),
                };
                let limit = match object.get("limit") {
                    None => 20,
                    Some(Value::Number(limit)) => {
                        let Some(limit) = limit
                            .as_i64()
                            .map(|limit| limit.clamp(1, 50) as usize)
                            .or_else(|| limit.as_u64().map(|limit| limit.clamp(1, 50) as usize))
                        else {
                            return Ok(tool_error("`limit` must be an integer"));
                        };
                        limit
                    }
                    Some(_) => return Ok(tool_error("`limit` must be an integer")),
                };
                let include_archived = match object.get("include_archived") {
                    None => false,
                    Some(Value::Bool(value)) => *value,
                    Some(_) => return Ok(tool_error("`include_archived` must be a boolean")),
                };
                match self
                    .factory
                    .search_personas(project.org_id, query, include_archived, limit as i64)
                    .await
                {
                    Ok(personas) => Ok(tool_result(json!(personas), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "read_customer_sheet" => {
                if let Err(err) = only_keys(object, &["project_id", "sheet_id"]) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let sheet_id = match uuid_arg(object, "sheet_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                if let Err(err) = self
                    .factory
                    .get_project_for_subject(project_id, &self.actor.subject)
                    .await
                {
                    return Ok(tool_error(err.to_string()));
                }
                match self.factory.read_customer_sheet(project_id, sheet_id).await {
                    Ok(Some(sheet)) => Ok(tool_result(json!(sheet), false)),
                    Ok(None) => Ok(tool_error("customer sheet not found")),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_customer_intake" => {
                if let Err(err) = only_keys(object, &["project_id", "intake_id"]) {
                    return Ok(err);
                }
                let project_id = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let intake_id = match uuid_arg(object, "intake_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                if let Err(err) = self
                    .factory
                    .get_project_for_subject(project_id, &self.actor.subject)
                    .await
                {
                    return Ok(tool_error(err.to_string()));
                }
                match self
                    .factory
                    .customer_intake_status(project_id, intake_id)
                    .await
                {
                    Ok(Some(intake)) => Ok(tool_result(json!(intake), false)),
                    Ok(None) => Ok(tool_error("customer intake not found")),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "write_discovery" => {
                if let Err(err) = only_keys(object, &["project_id", "operations"]) {
                    return Ok(err);
                }
                let project = match uuid_arg(object, "project_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let Some(operations) = object.get("operations").and_then(Value::as_array) else {
                    return Ok(tool_error("`operations` must be an array"));
                };
                match crate::discovery::apply_discovery_batch(
                    &self.factory,
                    &self.actor,
                    project,
                    json!({ "operations": operations }),
                )
                .await
                {
                    Ok(result) => Ok(tool_result(result, false)),
                    Err(err) => Ok(tool_error(err.message())),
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
            "read_skill_file" => {
                if let Err(err) = only_keys(object, &["name", "path"]) {
                    return Ok(err);
                }
                let name = match required_string(object, "name") {
                    Ok(name) => name,
                    Err(err) => return Ok(err),
                };
                let path = match required_string(object, "path") {
                    Ok(path) => path,
                    Err(err) => return Ok(err),
                };
                match self.factory.read_skill_file(&name, &path).await {
                    Ok(file) => Ok(tool_result(json!(file), false)),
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
            "open_workspace" => {
                if let Err(err) = only_keys(object, &["thread_id"]) {
                    return Ok(err);
                }
                let thread_id = match uuid_arg(object, "thread_id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.open_workspace(thread_id).await {
                    Ok(workspace) => Ok(tool_result(json!(workspace), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "close_workspace" => {
                if let Err(err) = only_keys(object, &["id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.close_workspace(id).await {
                    Ok(workspace) => Ok(tool_result(json!(workspace), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "list_workspace_files" => {
                if let Err(err) = only_keys(object, &["id", "path"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let path = match object.get("path") {
                    None => String::new(),
                    Some(Value::String(path)) => path.clone(),
                    Some(_) => return Ok(tool_error("`path` must be a string")),
                };
                match self.factory.list_workspace_files(id, &path).await {
                    Ok(listing) => Ok(tool_result(json!(listing), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "read_workspace_file" => {
                if let Err(err) = only_keys(object, &["id", "path"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let path = match object.get("path") {
                    Some(Value::String(path)) => path.clone(),
                    _ => return Ok(tool_error("`path` must be a string")),
                };
                match self.factory.read_workspace_file(id, &path).await {
                    Ok(file) => Ok(tool_result(json!(file), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "write_workspace_file" => {
                if let Err(err) = only_keys(object, &["id", "path", "content"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let path = match object.get("path") {
                    Some(Value::String(path)) => path.clone(),
                    _ => return Ok(tool_error("`path` must be a string")),
                };
                let content = match object.get("content") {
                    Some(Value::String(content)) => content.clone(),
                    _ => return Ok(tool_error("`content` must be a string")),
                };
                match self.factory.write_workspace_file(id, &path, &content).await {
                    Ok(result) => Ok(tool_result(json!(result), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "delete_workspace_file" => {
                if let Err(err) = only_keys(object, &["id", "path"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let path = match object.get("path") {
                    Some(Value::String(path)) => path.clone(),
                    _ => return Ok(tool_error("`path` must be a string")),
                };
                match self.factory.delete_workspace_file(id, &path).await {
                    Ok(result) => Ok(tool_result(json!(result), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "get_workspace_diff" => {
                if let Err(err) = only_keys(object, &["id"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                match self.factory.workspace_diff(id).await {
                    Ok(diff) => Ok(tool_result(json!(diff), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "run_workspace_check" => {
                if let Err(err) = only_keys(object, &["id", "check"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let check = match object.get("check") {
                    Some(Value::String(check)) => check.clone(),
                    _ => return Ok(tool_error("`check` must be a string")),
                };
                match self.factory.run_workspace_check(id, &check).await {
                    Ok(result) => Ok(tool_result(json!(result), false)),
                    Err(err) => Ok(tool_error(err.to_string())),
                }
            }
            "publish_workspace" => {
                if let Err(err) = only_keys(object, &["id", "title", "body"]) {
                    return Ok(err);
                }
                let id = match uuid_arg(object, "id") {
                    Ok(id) => id,
                    Err(err) => return Ok(err),
                };
                let title = match object.get("title") {
                    Some(Value::String(title)) => title.clone(),
                    _ => return Ok(tool_error("`title` must be a string")),
                };
                let body = match object.get("body") {
                    None => String::new(),
                    Some(Value::String(body)) => body.clone(),
                    Some(_) => return Ok(tool_error("`body` must be a string")),
                };
                match self.factory.publish_workspace(id, &title, &body).await {
                    Ok(result) => Ok(tool_result(json!(result), false)),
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

    /// The registry catalog parsed into MCP tool models, including the
    /// MCP-only `wait_for_attempt` helper.
    pub fn wire_tools(&self) -> Vec<rmcp::model::Tool> {
        self.tools()
            .get("tools")
            .and_then(Value::as_array)
            .map(|tools| {
                tools
                    .iter()
                    .map(|tool| {
                        serde_json::from_value(tool.clone())
                            .expect("registry tool is a valid MCP tool")
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn tool(&self, name: &str) -> Option<rmcp::model::Tool> {
        self.wire_tools().into_iter().find(|tool| tool.name == name)
    }
}

/// How long a client may reuse a skills answer. Stored skills can change, so
/// the window is short.
const SKILLS_TTL_MS: u64 = 30_000;

/// The MCP server. One handler is shared by the stdio and Streamable HTTP
/// transports; all state lives in the [`Factory`], never in the handler.
#[derive(Clone)]
pub struct WorkbenchHandler {
    toolset: Toolset,
    tasks: TaskManager,
}

impl WorkbenchHandler {
    pub fn new(factory: Arc<Factory>) -> Self {
        Self::with_tasks(factory, TaskManager::new())
    }

    /// Share one task store across handler instances. The stateless HTTP
    /// transport creates a handler per request, so task state cannot live in
    /// the handler itself.
    pub fn with_tasks(factory: Arc<Factory>, tasks: TaskManager) -> Self {
        Self::with_tasks_and_actor(factory, tasks, Actor::local())
    }

    pub fn with_tasks_and_actor(factory: Arc<Factory>, tasks: TaskManager, actor: Actor) -> Self {
        Self {
            toolset: Toolset::with_actor(factory, actor),
            tasks,
        }
    }
}

impl ServerHandler for WorkbenchHandler {
    fn get_info(&self) -> rmcp::model::ServerConfig {
        let mut info = rmcp::model::ServerConfig::new(
            rmcp::model::ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .enable_prompts()
                .enable_tasks()
                .enable_skills_with_directory_read()
                .build(),
        );
        info.protocol_version = rmcp::model::ProtocolVersion::V_2026_07_28;
        info.server_info =
            rmcp::model::Implementation::new("workbench", BuildInfo::CURRENT.display_version());
        // `Server::build` refuses to start on an invalid catalog; this only
        // keeps a handler built without it from panicking or going silent.
        info.instructions = Some(
            workbench_core::skills::guidance()
                .unwrap_or_else(|err| format!("The factory guidance is unavailable: {err}")),
        );
        info
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [rmcp::model::ProtocolVersion]> {
        Cow::Borrowed(&[rmcp::model::ProtocolVersion::V_2026_07_28])
    }

    /// Revision `2026-07-28` has no `initialize` handshake: the handshake is
    /// `server/discover`. rmcp's default answers `initialize` with `-32022` and
    /// lists the request's own version as supported; answer it like any other
    /// unknown method instead, naming the revision a client should use.
    async fn initialize(
        &self,
        _request: rmcp::model::InitializeRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<rmcp::model::InitializeResult, ErrorData> {
        let versions = self.supported_protocol_versions();
        let supported: Vec<&str> = versions
            .iter()
            .map(rmcp::model::ProtocolVersion::as_str)
            .collect();
        let mut error = ErrorData::method_not_found::<rmcp::model::InitializeResultMethod>();
        error.data = Some(json!({ "supported": supported }));
        Err(error)
    }

    async fn list_tools(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<rmcp::model::ListToolsResult, ErrorData> {
        Ok(
            rmcp::model::ListToolsResult::with_all_items(self.toolset.wire_tools())
                .with_ttl_ms(300_000)
                .with_cache_scope(rmcp::model::CacheScope::Public),
        )
    }

    fn get_tool(&self, name: &str) -> Option<rmcp::model::Tool> {
        self.toolset.tool(name)
    }

    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<rmcp::model::CallToolResponse, ErrorData> {
        let arguments = request
            .arguments
            .map(Value::Object)
            .unwrap_or_else(|| json!({}));
        let client_supports_tasks = _context
            .client_capabilities()
            .is_some_and(|capabilities| capabilities.supports_tasks());
        if client_supports_tasks
            && matches!(request.name.as_ref(), "submit_attempt" | "start_work_item")
        {
            let value = match self.toolset.call(&request.name, arguments).await {
                Ok(value) => value,
                Err((code, message)) => {
                    return Err(ErrorData::new(
                        rmcp::model::ErrorCode(code as i32),
                        message,
                        None,
                    ))
                }
            };
            if let Some(attempt_id) = attempt_id_of(&value) {
                let factory = Arc::clone(&self.toolset.factory);
                let public = factory.public().clone();
                let task = self.tasks.spawn(
                    TaskOptions::new()
                        .with_ttl_ms(86_400_000)
                        .with_poll_interval_ms(1_000)
                        .with_status_message("queued"),
                    move |context| {
                        Box::pin(async move {
                            loop {
                                if context.is_cancel_requested() {
                                    return Err(TaskExit::Cancelled);
                                }
                                let attempt =
                                    factory.get_attempt(attempt_id).await.map_err(|err| {
                                        TaskExit::Error(ErrorData::internal_error(
                                            err.to_string(),
                                            None,
                                        ))
                                    })?;
                                context.set_status_message(attempt.stage.as_str());
                                if attempt.stage.is_terminal() {
                                    let mut value =
                                        serde_json::to_value(&attempt).unwrap_or(Value::Null);
                                    public.scrub_value(&mut value);
                                    return Ok(CallToolResult::structured(value));
                                }
                                tokio::select! {
                                    _ = context.cancelled() => return Err(TaskExit::Cancelled),
                                    _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                                }
                            }
                        })
                    },
                );
                return Ok(rmcp::model::CallToolResponse::Task(
                    rmcp::model::CreateTaskResult::new(task),
                ));
            }
            return Ok(call_tool_result(value).into());
        }
        match self.toolset.call(&request.name, arguments).await {
            Ok(value) => Ok(call_tool_result(value).into()),
            Err((code, message)) => Err(ErrorData::new(
                rmcp::model::ErrorCode(code as i32),
                message,
                None,
            )),
        }
    }

    async fn get_task(
        &self,
        request: rmcp::model::GetTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<rmcp::model::GetTaskResult, ErrorData> {
        Ok(rmcp::model::GetTaskResult::new(
            self.tasks.get_task(&request.task_id)?,
        ))
    }

    async fn update_task(
        &self,
        request: rmcp::model::UpdateTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<(), ErrorData> {
        self.tasks
            .update_task(&request.task_id, request.input_responses)
    }

    async fn cancel_task(
        &self,
        request: rmcp::model::CancelTaskParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<(), ErrorData> {
        self.tasks.cancel_task(&request.task_id)
    }

    async fn list_resources(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<rmcp::model::ListResourcesResult, ErrorData> {
        Ok(
            rmcp::model::ListResourcesResult::with_all_items(self.root_resources())
                .with_ttl_ms(30_000)
                .with_cache_scope(rmcp::model::CacheScope::Public),
        )
    }

    async fn list_resource_templates(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<rmcp::model::ListResourceTemplatesResult, ErrorData> {
        Ok(
            rmcp::model::ListResourceTemplatesResult::with_all_items(self.resource_templates())
                .with_ttl_ms(30_000)
                .with_cache_scope(rmcp::model::CacheScope::Public),
        )
    }

    async fn list_prompts(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<rmcp::model::ListPromptsResult, ErrorData> {
        Ok(
            rmcp::model::ListPromptsResult::with_all_items(self.prompts())
                .with_ttl_ms(300_000)
                .with_cache_scope(rmcp::model::CacheScope::Public),
        )
    }

    async fn get_prompt(
        &self,
        request: rmcp::model::GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<rmcp::model::GetPromptResponse, ErrorData> {
        self.prompt(request).map(Into::into)
    }

    async fn list_skills(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<rmcp::model::ListSkillsResult, ErrorData> {
        let skills = self
            .toolset
            .factory
            .list_skills()
            .await
            .map_err(|err| ErrorData::internal_error(err.to_string(), None))?;
        Ok(
            rmcp::model::ListSkillsResult::with_all_items(skills.iter().map(wire_skill).collect())
                .with_ttl_ms(SKILLS_TTL_MS)
                .with_cache_scope(rmcp::model::CacheScope::Private),
        )
    }

    async fn get_skill(
        &self,
        request: rmcp::model::GetSkillRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<rmcp::model::GetSkillResult, ErrorData> {
        let uri = request.uri;
        let Some((name, workbench_core::skills::SKILL_FILE)) = split_skill_uri(&uri) else {
            return Err(skill_not_found(&uri));
        };
        let skill = self.skill(&uri, name).await?;
        Ok(rmcp::model::GetSkillResult::new(wire_skill(&skill))
            .with_ttl_ms(SKILLS_TTL_MS)
            .with_cache_scope(rmcp::model::CacheScope::Private))
    }

    async fn read_resource_directory(
        &self,
        request: rmcp::model::ReadResourceDirectoryRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<rmcp::model::ReadResourceDirectoryResult, ErrorData> {
        let uri = request.uri;
        let (name, path) = split_skill_uri(&uri).ok_or_else(|| skill_not_found(&uri))?;
        let skill = self.skill(&uri, name).await?;
        let children = skill_directory(&skill, path.trim_end_matches('/'))
            .ok_or_else(|| skill_not_found(&uri))?;
        Ok(
            rmcp::model::ReadResourceDirectoryResult::with_all_items(children)
                .with_ttl_ms(SKILLS_TTL_MS)
                .with_cache_scope(rmcp::model::CacheScope::Private),
        )
    }

    async fn read_resource(
        &self,
        request: rmcp::model::ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<rmcp::model::ReadResourceResponse, ErrorData> {
        let (mime_type, text) = self.read_resource_value(&request.uri).await?;
        let ttl_ms = if request.uri.starts_with(SKILL_SCHEME) {
            SKILLS_TTL_MS
        } else {
            0
        };
        Ok(
            rmcp::model::ReadResourceResult::new(vec![rmcp::model::ResourceContents::text(
                text,
                request.uri,
            )
            .with_mime_type(mime_type)])
            .with_ttl_ms(ttl_ms)
            .with_cache_scope(rmcp::model::CacheScope::Private)
            .into(),
        )
    }
}

impl WorkbenchHandler {
    fn prompts(&self) -> Vec<rmcp::model::Prompt> {
        let argument = |name: &str, description: &str, required: bool| {
            rmcp::model::PromptArgument::new(name)
                .with_description(description)
                .with_required(required)
        };
        vec![
            rmcp::model::Prompt::new(
                "ship_feature",
                Some("Ship a feature through the factory."),
                Some(vec![
                    argument("description", "What to build.", true),
                    argument("project_slug", "Project to build into.", false),
                ]),
            )
            .with_title("Ship a feature"),
            rmcp::model::Prompt::new(
                "fix_failed_attempt",
                Some("Diagnose a failed attempt and retry it."),
                Some(vec![argument("attempt_id", "Failed attempt UUID.", true)]),
            )
            .with_title("Fix a failed attempt"),
            rmcp::model::Prompt::new(
                "triage_board",
                Some("Summarize a project's board and suggest moves."),
                Some(vec![
                    argument("org_id", "Org UUID that owns the project.", true),
                    argument("project_slug", "Project to triage.", true),
                ]),
            )
            .with_title("Triage the board"),
            rmcp::model::Prompt::new(
                "review_deployment",
                Some("Verify a project's deployed app and report."),
                Some(vec![
                    argument("org_id", "Org UUID that owns the project.", true),
                    argument("project_slug", "Project to review.", true),
                ]),
            )
            .with_title("Review a deployment"),
        ]
    }

    fn prompt(
        &self,
        request: rmcp::model::GetPromptRequestParams,
    ) -> std::result::Result<rmcp::model::GetPromptResult, ErrorData> {
        let arguments = request.arguments.unwrap_or_default();
        let required = |key: &str| {
            arguments
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .ok_or_else(|| {
                    ErrorData::invalid_params(
                        format!("`{key}` is required for {}", request.name),
                        None,
                    )
                })
        };
        let project_line = |slug: Option<&str>, org_id: Option<&str>| {
            match (slug, org_id) {
            (Some(slug), Some(org_id)) => format!(
                "Use project `{slug}` (resource: workbench://orgs/{org_id}/projects/{slug})."
            ),
            (Some(slug), None) => format!(
                "Choose an org with `list_orgs`, then read the project at `workbench://orgs/{{org_id}}/projects/{slug}`."
            ),
            (None, _) => "Find an existing project with `list_projects` or `get_project`, or create one with `create_project`.".to_string(),
        }
        };
        let skill_line = |name: &str| {
            format!(
                "Load the built-in skill `{name}` first: read `skill://{name}/SKILL.md`, or call `get_skill` with `{name}`."
            )
        };
        let (description, text) = match request.name.as_str() {
            "ship_feature" => {
                let description = required("description")?;
                let slug = arguments.get("project_slug").and_then(Value::as_str);
                let org_id = arguments.get("org_id").and_then(Value::as_str);
                (
                    "Ship a feature through the factory",
                    format!(
                        "Ship this feature with the workbench factory.\n\n{}\n\n{}\n\n1. Call `submit_attempt` with the project id and this prompt: {description}\n2. Call `wait_for_attempt` until the attempt is deployed or failed.\n3. Report the deployment URL, or the error if it failed.",
                        skill_line("shipping-attempts"),
                        project_line(slug, org_id)
                    ),
                )
            }
            "fix_failed_attempt" => {
                let attempt_id = required("attempt_id")?;
                (
                    "Diagnose and retry a failed attempt",
                    format!(
                        "Diagnose the failed attempt `{attempt_id}`.\n\n{}\n\n1. Read `workbench://attempts/{attempt_id}` and `workbench://attempts/{attempt_id}/logs`.\n2. Explain the failure in one paragraph.\n3. Submit a corrected attempt on the same project with `submit_attempt`.\n4. Call `wait_for_attempt` until it is terminal, then report the URL or the new error.",
                        skill_line("diagnosing-failures")
                    ),
                )
            }
            "triage_board" => {
                let slug = required("project_slug")?;
                let org_id = required("org_id")?;
                (
                    "Triage a project's board",
                    format!(
                        "Triage project `{slug}`.\n\n{}\n\n1. Read `workbench://orgs/{org_id}/projects/{slug}/board` and call `get_overview`.\n2. Summarize what is running and what needs attention.\n3. Recommend the next moves. Do not change state unless asked.",
                        skill_line("working-the-board")
                    ),
                )
            }
            "review_deployment" => {
                let slug = required("project_slug")?;
                let org_id = required("org_id")?;
                (
                    "Review a deployed project",
                    format!(
                        "Review project `{slug}`.\n\n{}\n\n1. Read `workbench://orgs/{org_id}/projects/{slug}` and `workbench://orgs/{org_id}/projects/{slug}/board`.\n2. Fetch the project's app URL and check that it serves the deployed page.\n3. Report the URL, the latest attempt stage, and any mismatch.",
                        skill_line("shipping-attempts")
                    ),
                )
            }
            other => {
                return Err(ErrorData::invalid_params(
                    format!("unknown prompt: {other}"),
                    None,
                ))
            }
        };
        Ok(
            rmcp::model::GetPromptResult::new(vec![rmcp::model::PromptMessage::new_text(
                rmcp::model::Role::User,
                text,
            )])
            .with_description(description),
        )
    }

    fn root_resources(&self) -> Vec<rmcp::model::Resource> {
        let entries = [
            ("workbench://orgs", "orgs", "Your orgs"),
            ("workbench://deliveries", "deliveries", "Webhook deliveries"),
            ("workbench://agents", "agents", "Agent definitions"),
            ("workbench://triggers", "triggers", "Event triggers"),
            ("workbench://runs", "runs", "Event-agent runs"),
        ];
        entries
            .into_iter()
            .map(|(uri, name, title)| {
                rmcp::model::Resource::new(uri, name)
                    .with_title(title)
                    .with_description(title)
                    .with_mime_type("application/json")
            })
            .collect()
    }

    fn resource_templates(&self) -> Vec<rmcp::model::ResourceTemplate> {
        let entries = [
            (
                "workbench://orgs/{org_id}/projects",
                "org-projects",
                "Projects in one org",
            ),
            (
                "workbench://orgs/{org_id}/projects/{slug}",
                "project",
                "One project",
            ),
            (
                "workbench://orgs/{org_id}/projects/{slug}/board",
                "project-board",
                "A project's board",
            ),
            (
                "workbench://orgs/{org_id}/projects/{slug}/attempts",
                "project-attempts",
                "A project's attempts",
            ),
            ("workbench://attempts/{id}", "attempt", "One attempt"),
            (
                "workbench://attempts/{id}/logs",
                "attempt-logs",
                "One attempt's logs",
            ),
            ("workbench://deliveries/{id}", "delivery", "One delivery"),
            ("workbench://agents/{name}", "agent", "One agent"),
            ("workbench://triggers/{id}", "trigger", "One trigger"),
            ("workbench://runs/{id}", "run", "One run"),
        ];
        entries
            .into_iter()
            .map(|(template, name, title)| {
                rmcp::model::ResourceTemplate::new(template, name)
                    .with_title(title)
                    .with_description(title)
            })
            .collect()
    }

    async fn read_resource_value(
        &self,
        uri: &str,
    ) -> std::result::Result<(&'static str, String), ErrorData> {
        if uri.starts_with(SKILL_SCHEME) {
            return self.read_skill_file(uri).await;
        }
        let path = uri
            .strip_prefix("workbench://")
            .ok_or_else(|| resource_not_found(uri))?;
        let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
        if segments.iter().any(|part| part.contains('?')) {
            return Err(resource_not_found(uri));
        }
        match segments.as_slice() {
            ["orgs"] => {
                self.json(
                    self.toolset
                        .factory
                        .list_orgs(&self.toolset.actor.subject)
                        .await,
                )
                .await
            }
            ["orgs", org_id, "projects"] => {
                let org_id = uuid(org_id).ok_or_else(|| resource_not_found(uri))?;
                let projects = self
                    .toolset
                    .factory
                    .list_projects_in_org(org_id, &self.toolset.actor.subject)
                    .await;
                let public = self.toolset.factory.public();
                self.json(projects.map(|projects| public.projects(&projects)))
                    .await
            }
            ["orgs", org_id, "projects", slug] => {
                let org_id = uuid(org_id).ok_or_else(|| resource_not_found(uri))?;
                let project = self
                    .toolset
                    .factory
                    .get_project_by_org_slug(org_id, &self.toolset.actor.subject, slug)
                    .await
                    .map_err(|_| resource_not_found(uri))?;
                self.json(Ok(self.toolset.factory.public().project(&project)))
                    .await
            }
            ["orgs", org_id, "projects", slug, "board"] => {
                let org_id = uuid(org_id).ok_or_else(|| resource_not_found(uri))?;
                let project = self
                    .project_by_org_slug(org_id, slug)
                    .await
                    .ok_or_else(|| resource_not_found(uri))?;
                self.json(self.toolset.factory.board(project.id).await)
                    .await
            }
            ["orgs", org_id, "projects", slug, "attempts"] => {
                let org_id = uuid(org_id).ok_or_else(|| resource_not_found(uri))?;
                let project = self
                    .project_by_org_slug(org_id, slug)
                    .await
                    .ok_or_else(|| resource_not_found(uri))?;
                self.json(self.toolset.factory.list_attempts(project.id).await)
                    .await
            }
            ["attempts", id] => {
                let id = uuid(id).ok_or_else(|| resource_not_found(uri))?;
                self.json(self.toolset.factory.get_attempt(id).await).await
            }
            ["attempts", id, "logs"] => {
                let id = uuid(id).ok_or_else(|| resource_not_found(uri))?;
                let attempt = self
                    .toolset
                    .factory
                    .get_attempt(id)
                    .await
                    .map_err(|_| resource_not_found(uri))?;
                Ok(("text/markdown", attempt_logs(&attempt)))
            }
            ["deliveries"] => {
                self.json(self.toolset.factory.list_deliveries().await)
                    .await
            }
            ["deliveries", id] => {
                let id = uuid(id).ok_or_else(|| resource_not_found(uri))?;
                self.json(self.toolset.factory.get_delivery(id).await).await
            }
            ["agents"] => self.json(self.toolset.factory.list_agents().await).await,
            ["agents", name] => self.json(self.toolset.factory.get_agent(name).await).await,
            ["triggers"] => self.json(self.toolset.factory.list_triggers().await).await,
            ["triggers", id] => {
                let id = uuid(id).ok_or_else(|| resource_not_found(uri))?;
                self.json(self.toolset.factory.get_trigger(id).await).await
            }
            ["runs"] => self.json(self.toolset.factory.list_runs().await).await,
            ["runs", id] => {
                let id = uuid(id).ok_or_else(|| resource_not_found(uri))?;
                self.json(self.toolset.factory.get_run(id).await).await
            }
            _ => Err(resource_not_found(uri)),
        }
    }

    async fn skill(&self, uri: &str, name: &str) -> std::result::Result<Skill, ErrorData> {
        self.toolset
            .factory
            .get_skill(name)
            .await
            .map_err(|err| skill_error(uri, err))
    }

    async fn read_skill_file(
        &self,
        uri: &str,
    ) -> std::result::Result<(&'static str, String), ErrorData> {
        let (name, path) = split_skill_uri(uri).ok_or_else(|| skill_not_found(uri))?;
        let file = self
            .toolset
            .factory
            .read_skill_file(name, path)
            .await
            .map_err(|err| skill_error(uri, err))?;
        Ok((file.media_type, file.text))
    }

    async fn project_by_org_slug(
        &self,
        org_id: uuid::Uuid,
        slug: &str,
    ) -> Option<workbench_core::Project> {
        self.toolset
            .factory
            .get_project_by_org_slug(org_id, &self.toolset.actor.subject, slug)
            .await
            .ok()
    }

    async fn json<T: serde::Serialize>(
        &self,
        value: workbench_core::Result<T>,
    ) -> std::result::Result<(&'static str, String), ErrorData> {
        let value = value.map_err(|_| ErrorData::internal_error("read failed", None))?;
        let mut value = serde_json::to_value(&value)
            .map_err(|err| ErrorData::internal_error(err.to_string(), None))?;
        self.toolset.factory.public().scrub_value(&mut value);
        let text = serde_json::to_string_pretty(&value)
            .map_err(|err| ErrorData::internal_error(err.to_string(), None))?;
        Ok(("application/json", text))
    }
}

fn attempt_id_of(value: &Value) -> Option<Uuid> {
    value
        .get("structuredContent")
        .and_then(|value| value.get("id"))
        .and_then(Value::as_str)
        .and_then(|id| Uuid::parse_str(id).ok())
}

fn uuid(value: &str) -> Option<Uuid> {
    Uuid::parse_str(value).ok()
}

fn resource_not_found(uri: &str) -> ErrorData {
    ErrorData::resource_not_found(
        format!("resource not found: {uri}"),
        Some(json!({ "uri": uri })),
    )
}

const SKILL_SCHEME: &str = "skill://";

fn skill_uri(name: &str, path: &str) -> String {
    format!("{SKILL_SCHEME}{name}/{path}")
}

/// Splits `skill://<name>/<path>` into the skill name and the path, which is
/// empty for the skill's root directory.
fn split_skill_uri(uri: &str) -> Option<(&str, &str)> {
    let rest = uri.strip_prefix(SKILL_SCHEME)?;
    if rest.contains(['?', '#']) {
        return None;
    }
    let (name, path) = rest.split_once('/').unwrap_or((rest, ""));
    (!name.is_empty()).then_some((name, path))
}

fn wire_skill(skill: &Skill) -> rmcp::model::Skill {
    rmcp::model::Skill::new(
        skill_uri(&skill.name, workbench_core::skills::SKILL_FILE),
        rmcp::model::SkillFrontmatter::new(&skill.name, &skill.description),
        rmcp::model::SkillResources::Files(
            skill
                .files
                .iter()
                .map(|file| {
                    rmcp::model::SkillResource::new(
                        skill_uri(&skill.name, &file.path),
                        &file.digest,
                        file.size as u64,
                    )
                })
                .collect(),
        ),
    )
}

/// The direct children of `dir` (a path inside the skill, empty for its root):
/// files with size and media type, and subdirectories. `None` when no file
/// of the skill lives under `dir`.
fn skill_directory(skill: &Skill, dir: &str) -> Option<Vec<rmcp::model::Resource>> {
    let prefix = if dir.is_empty() {
        String::new()
    } else {
        format!("{dir}/")
    };
    let mut children: Vec<rmcp::model::Resource> = Vec::new();
    for file in &skill.files {
        let Some(rest) = file.path.strip_prefix(&prefix) else {
            continue;
        };
        let child = match rest.split_once('/') {
            None => rmcp::model::Resource::new(skill_uri(&skill.name, &file.path), rest)
                .with_mime_type(workbench_core::skills::media_type(&file.path))
                .with_size(file.size as u64),
            Some((subdirectory, _)) => rmcp::model::Resource::new(
                skill_uri(&skill.name, &format!("{prefix}{subdirectory}/")),
                subdirectory,
            )
            .with_mime_type(rmcp::model::DIRECTORY_MIME_TYPE),
        };
        if !children.iter().any(|existing| existing.uri == child.uri) {
            children.push(child);
        }
    }
    (!children.is_empty()).then_some(children)
}

/// An unknown skill or file is a bad parameter, not a missing resource: the
/// Skills extension specifies `-32602` for both.
fn skill_not_found(uri: &str) -> ErrorData {
    ErrorData::invalid_params(
        format!("skill resource not found: {uri}"),
        Some(json!({ "uri": uri })),
    )
}

fn skill_error(uri: &str, err: workbench_core::Error) -> ErrorData {
    match err {
        workbench_core::Error::SkillNotFound(_)
        | workbench_core::Error::SkillFileNotFound { .. } => skill_not_found(uri),
        workbench_core::Error::InvalidRequest(message) => ErrorData::invalid_params(message, None),
        other => ErrorData::internal_error(other.to_string(), None),
    }
}

fn attempt_logs(attempt: &Attempt) -> String {
    let mut text = format!(
        "# Attempt {}\n\n- project: {}\n- stage: {}\n- created: {}\n",
        attempt.id,
        attempt.project_id,
        attempt.stage.as_str(),
        attempt.created_at
    );
    if let Some(error) = &attempt.error {
        text.push_str(&format!("\n**Error:** {error}\n"));
    }
    text.push_str("\n## Logs\n\n");
    for line in &attempt.logs {
        text.push_str(&format!("- {} {}\n", line.at, line.message));
    }
    text
}

/// MCP stdio transport: one JSON-RPC message per line, responses on stdout,
/// logs on stderr. The protocol lifecycle and framing belong to rmcp.
pub async fn serve_stdio(factory: Arc<Factory>, actor: Actor) -> anyhow::Result<()> {
    let service = rmcp::service::serve_directly::<RoleServer, _, _, _, _>(
        WorkbenchHandler::with_tasks_and_actor(factory, TaskManager::new(), actor),
        rmcp::transport::stdio(),
        None,
    );
    service.waiting().await?;
    Ok(())
}

/// Streamable HTTP service for `/mcp`: stateless, JSON responses, no session.
pub fn http_service(
    factory: Arc<Factory>,
    tasks: TaskManager,
    actor: Actor,
) -> StreamableHttpService<WorkbenchHandler, NeverSessionManager> {
    StreamableHttpService::new(
        move || {
            Ok(WorkbenchHandler::with_tasks_and_actor(
                Arc::clone(&factory),
                tasks.clone(),
                actor.clone(),
            ))
        },
        Arc::new(NeverSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_stateless_protocol_metadata_required(true)
            .disable_allowed_hosts(),
    )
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

/// Converts the internal tool envelope into an rmcp result. Success keeps the
/// value exactly as produced; array values are valid structured content.
fn call_tool_result(value: Value) -> CallToolResult {
    let is_error = value
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let text = value
        .get("content")
        .and_then(Value::as_array)
        .and_then(|content| content.first())
        .and_then(|block| block.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if is_error {
        return CallToolResult::error(vec![ContentBlock::text(text)]);
    }
    let structured = value
        .get("structuredContent")
        .cloned()
        .unwrap_or(Value::Null);
    let mut result = CallToolResult::structured(structured);
    result.content = vec![ContentBlock::text(text)];
    result
}

/// The internal envelope keeps one JSON rendering for the console and the
/// structured value for protocol clients.
fn tool_result(value: Value, is_error: bool) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string());
    if is_error {
        return json!({
            "content": [{ "type": "text", "text": text }],
            "isError": true,
        });
    }
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": value,
        "isError": false,
    })
}

fn tool_error(message: impl Into<String>) -> Value {
    tool_result(json!({ "error": message.into() }), true)
}

fn tools() -> Value {
    api::mcp_tools()
}
