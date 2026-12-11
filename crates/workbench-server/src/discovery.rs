use crate::web::{
    body_object, decode_body, reject_unknown, ApiError, AttachPersonaBody, JobBody, StoryBody,
};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;
use workbench_core::{
    Actor, DiscoveryRevision, Factory, Job, JobContent, Origin, Persona, PersonaContent,
    RosterEntry, UserStory,
};

#[derive(serde::Serialize)]
pub(crate) struct DiscoveryView {
    pub(crate) roster: Vec<RosterEntry>,
    pub(crate) stories: Vec<UserStory>,
    pub(crate) jobs: Vec<Job>,
    pub(crate) newest_revision: Option<DiscoveryRevision>,
    pub(crate) newest_approved_revision: Option<DiscoveryRevision>,
}

pub(crate) async fn discovery_view(
    factory: &Factory,
    project: Uuid,
) -> workbench_core::Result<(DiscoveryView, String)> {
    let working = factory.get_discovery(project).await?;
    let digest = working.canonical_digest();
    let revisions = factory.list_discovery_revisions(project).await?;
    Ok((
        DiscoveryView {
            roster: working.roster,
            stories: working.stories,
            jobs: working.jobs,
            newest_revision: revisions.first().cloned(),
            newest_approved_revision: revisions
                .into_iter()
                .find(|revision| revision.approved_at.is_some()),
        },
        digest,
    ))
}

pub(crate) async fn apply_discovery_batch(
    factory: &Factory,
    actor: &Actor,
    project: Uuid,
    value: Value,
) -> Result<Value, ApiError> {
    let operations = parse_discovery_batch(factory, actor, project, value, false).await?;
    factory.apply_discovery_batch(&operations).await?;
    let (view, digest) = discovery_view(factory, project).await?;
    Ok(json!({ "applied": operations.len(), "digest": digest, "working_set": view }))
}

pub(crate) async fn parse_discovery_batch(
    factory: &Factory,
    actor: &Actor,
    project: Uuid,
    value: Value,
    assign_persona_ids: bool,
) -> Result<Vec<workbench_core::store::DiscoveryBatchOperation>, ApiError> {
    let object = body_object(value)?;
    reject_unknown(&object, &["operations"])?;
    let items = object
        .get("operations")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::BadRequest("`operations` must be an array".into()))?;
    if items.is_empty() {
        return Err(ApiError::BadRequest(
            "`operations` must not be empty".into(),
        ));
    }
    let project_record = factory.get_project(project).await?;
    let now = workbench_core::domain::now();
    let mut operations = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let parsed = (|| -> Result<workbench_core::store::DiscoveryBatchOperation, ApiError> {
            let item = body_object(item.clone())?;
            reject_unknown(&item, &["type", "arguments"])?;
            let name = item.get("type").and_then(Value::as_str).ok_or_else(|| {
                ApiError::BadRequest(format!("operation {index} requires a string type"))
            })?;
            let args = body_object(item.get("arguments").cloned().ok_or_else(|| {
                ApiError::BadRequest(format!("operation {index} requires arguments"))
            })?)?;
            use workbench_core::store::DiscoveryBatchOperation as Op;
            let op = match name {
                "create_persona" => {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Input {
                        id: Option<Uuid>,
                        name: String,
                        role: String,
                        #[serde(default)]
                        goals: Vec<String>,
                        #[serde(default)]
                        pains: Vec<String>,
                        #[serde(default)]
                        constraints: Vec<String>,
                    }
                    let v: Input = decode_body(Value::Object(args))?;
                    let id = if assign_persona_ids { None } else { v.id };
                    let persona = Persona {
                        id: id.unwrap_or_else(Uuid::new_v4),
                        org_id: project_record.org_id,
                        name: v.name,
                        role: v.role,
                        goals: v.goals,
                        pains: v.pains,
                        constraints: v.constraints,
                        version: 1,
                        origin: Origin::Assistant,
                        created_by: actor.subject.clone(),
                        updated_by: actor.subject.clone(),
                        created_at: now,
                        updated_at: now,
                        archived_at: None,
                    };
                    Op::CreatePersona(persona)
                }
                "update_persona" => {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Input {
                        persona_id: Uuid,
                        base_version: i32,
                        name: String,
                        role: String,
                        #[serde(default)]
                        goals: Vec<String>,
                        #[serde(default)]
                        pains: Vec<String>,
                        #[serde(default)]
                        constraints: Vec<String>,
                    }
                    let v: Input = decode_body(Value::Object(args))?;
                    Op::UpdatePersona {
                        org_id: project_record.org_id,
                        persona_id: v.persona_id,
                        base_version: v.base_version,
                        content: PersonaContent {
                            name: v.name,
                            role: v.role,
                            goals: v.goals,
                            pains: v.pains,
                            constraints: v.constraints,
                        },
                        updated_by: actor.subject.clone(),
                    }
                }
                "archive_persona" => {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Input {
                        persona_id: Uuid,
                    }
                    let v: Input = decode_body(Value::Object(args))?;
                    Op::ArchivePersona {
                        org_id: project_record.org_id,
                        persona_id: v.persona_id,
                        archived_by: actor.subject.clone(),
                    }
                }
                "attach_persona" => {
                    let v: AttachPersonaBody = decode_body(Value::Object(args))?;
                    Op::AttachPersona {
                        project_id: project,
                        persona_id: v.persona_id,
                        version: v.version,
                    }
                }
                "detach_persona" => {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Input {
                        persona_id: Uuid,
                    }
                    let v: Input = decode_body(Value::Object(args))?;
                    Op::DetachPersona {
                        project_id: project,
                        persona_id: v.persona_id,
                    }
                }
                "create_story" => {
                    let v: StoryBody = decode_body(Value::Object(args))?;
                    Op::CreateStory {
                        project_id: project,
                        content: v.try_into()?,
                        created_by: actor.subject.clone(),
                    }
                }
                "update_story" => {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Input {
                        story_id: Uuid,
                        persona_id: Uuid,
                        title: String,
                        as_a: String,
                        i_want: String,
                        so_that: String,
                        acceptance_criteria: Vec<String>,
                        priority: Option<String>,
                    }
                    let v: Input = decode_body(Value::Object(args))?;
                    let content = StoryBody {
                        persona_id: v.persona_id,
                        title: v.title,
                        as_a: v.as_a,
                        i_want: v.i_want,
                        so_that: v.so_that,
                        acceptance_criteria: v.acceptance_criteria,
                        priority: v.priority,
                    }
                    .try_into()?;
                    Op::UpdateStory {
                        project_id: project,
                        story_id: v.story_id,
                        content,
                        updated_by: actor.subject.clone(),
                    }
                }
                "archive_story" => {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Input {
                        story_id: Uuid,
                    }
                    let v: Input = decode_body(Value::Object(args))?;
                    Op::ArchiveStory {
                        project_id: project,
                        story_id: v.story_id,
                        archived_by: actor.subject.clone(),
                    }
                }
                "create_job" => {
                    let v: JobBody = decode_body(Value::Object(args))?;
                    Op::CreateJob {
                        project_id: project,
                        content: v.into(),
                        created_by: actor.subject.clone(),
                    }
                }
                "update_job" => {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Input {
                        job_id: Uuid,
                        persona_id: Option<Uuid>,
                        situation: String,
                        motivation: String,
                        outcome: String,
                        workaround: Option<String>,
                    }
                    let v: Input = decode_body(Value::Object(args))?;
                    Op::UpdateJob {
                        project_id: project,
                        job_id: v.job_id,
                        content: JobContent {
                            persona_id: v.persona_id,
                            situation: v.situation,
                            motivation: v.motivation,
                            outcome: v.outcome,
                            workaround: v.workaround,
                        },
                        updated_by: actor.subject.clone(),
                    }
                }
                "archive_job" => {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Input {
                        job_id: Uuid,
                    }
                    let v: Input = decode_body(Value::Object(args))?;
                    Op::ArchiveJob {
                        project_id: project,
                        job_id: v.job_id,
                        archived_by: actor.subject.clone(),
                    }
                }
                _ => {
                    return Err(ApiError::BadRequest(format!(
                        "unknown discovery operation `{name}`"
                    )))
                }
            };
            Ok(op)
        })();
        operations.push(parsed.map_err(|error| batch_operation_error(index, error))?);
    }
    Ok(operations)
}

pub(crate) fn batch_operation_error(index: usize, error: ApiError) -> ApiError {
    let (status, error) = match error {
        ApiError::BadRequest(error) => (StatusCode::BAD_REQUEST, error),
        ApiError::NotFound(error) => (StatusCode::NOT_FOUND, error),
        ApiError::Forbidden(error) => (StatusCode::FORBIDDEN, error),
        ApiError::Conflict(error) => (StatusCode::CONFLICT, error),
        ApiError::DecisionBulkFailures { status, .. } => (status, "bulk answer rejected".into()),
        ApiError::PersonaConflict(_) => (StatusCode::CONFLICT, "persona version conflict".into()),
        ApiError::Gone(error) => (StatusCode::GONE, error),
        ApiError::Unavailable(error) => (StatusCode::SERVICE_UNAVAILABLE, error),
        ApiError::Internal(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal server error".into(),
        ),
        ApiError::BatchOperation { status, error, .. } => (status, error),
    };
    ApiError::BatchOperation {
        index,
        status,
        error,
    }
}
