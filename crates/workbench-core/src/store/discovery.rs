use super::*;
pub use crate::domain::DiscoveryBatchOperation;
use crate::domain::{
    DiscoveryRevision, DiscoveryRevisionId, DiscoveryWorkingSet, Job, JobContent, JobId,
    PersonaContent, PersonaId, PinnedPersonaVersion, Priority, ProjectId, UserStory,
    UserStoryContent, UserStoryId,
};
use sqlx::types::Json;

type DiscoverySnapshotRows = (Json<Vec<RosterEntry>>, Json<Vec<UserStory>>, Json<Vec<Job>>);

fn unbatch_error(error: Error) -> Error {
    match error {
        Error::DiscoveryBatchOperation { source, .. } => *source,
        other => other,
    }
}

impl PostgresStore {
    /// Reads the current roster pins, live stories and live jobs in one transaction.
    pub async fn get_discovery(&self, project_id: ProjectId) -> Result<DiscoveryWorkingSet> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let working_set = load_working_set(&mut tx, project_id).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(working_set)
    }

    /// Stores an immutable snapshot for an attempt or another future caller.
    pub async fn create_discovery_revision(
        &self,
        project_id: ProjectId,
        created_by: &str,
    ) -> Result<DiscoveryRevision> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        lock_revision_project(&mut tx, project_id).await?;
        let working_set = load_working_set(&mut tx, project_id).await?;
        let counter: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(counter), 0) + 1 FROM discovery_revisions WHERE project_id=$1",
        )
        .bind(project_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        let revision = new_revision(project_id, counter, working_set, created_by, None);
        insert_revision(&mut tx, &revision).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(revision)
    }

    pub async fn insert_attempt_with_revision(
        &self,
        mut attempt: crate::domain::Attempt,
        created_by: &str,
    ) -> Result<crate::domain::Attempt> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        lock_revision_project(&mut tx, attempt.project_id).await?;
        let month = crate::domain::model_usage_month(attempt.created_at);
        let reservation = super::usage::check_attempt_reservation(
            &mut tx,
            attempt.project_id,
            month,
            self.model_budgets,
        )
        .await?;
        let working_set = load_working_set(&mut tx, attempt.project_id).await?;
        let counter: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(counter), 0) + 1 FROM discovery_revisions WHERE project_id=$1",
        )
        .bind(attempt.project_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        let revision = new_revision(attempt.project_id, counter, working_set, created_by, None);
        insert_revision(&mut tx, &revision).await?;
        attempt.discovery_revision = counter;
        sqlx::query(
            "INSERT INTO attempts
             (id, project_id, name, prompt, stage, logs, error, deployment,
              work_item_id, origin_stage_id, discovery_revision, gate_decision_id,
              gate_checkpoint, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
        )
        .bind(attempt.id)
        .bind(attempt.project_id)
        .bind(&attempt.name)
        .bind(&attempt.prompt)
        .bind(attempt.stage.as_str())
        .bind(Json(&attempt.logs))
        .bind(&attempt.error)
        .bind(attempt.deployment.as_ref().map(Json))
        .bind(attempt.work_item_id)
        .bind(attempt.origin_stage_id)
        .bind(attempt.discovery_revision)
        .bind(attempt.gate_decision_id)
        .bind(attempt.gate_checkpoint.as_ref().map(Json))
        .bind(attempt.created_at)
        .bind(attempt.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(super::constraint_err)?;
        if let Some((org_id, tokens)) = reservation {
            super::usage::insert_attempt_reservation(
                &mut tx,
                attempt.id,
                attempt.project_id,
                org_id,
                month,
                tokens,
                attempt.created_at,
            )
            .await?;
        }
        sqlx::query("SELECT pg_notify($1, '')")
            .bind(super::NOTIFY_CHANNEL)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(attempt)
    }

    /// Approves the current working set, reusing the newest approved matching digest.
    pub async fn approve_discovery_revision(
        &self,
        project_id: ProjectId,
        approved_by: &str,
    ) -> Result<(DiscoveryRevision, bool)> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        lock_revision_project(&mut tx, project_id).await?;
        let working_set = load_working_set(&mut tx, project_id).await?;
        if working_set.roster.is_empty()
            && working_set.stories.is_empty()
            && working_set.jobs.is_empty()
        {
            return Err(Error::Conflict(
                "an empty discovery working set cannot be approved".into(),
            ));
        }
        let digest = working_set.canonical_digest();
        if let Some(row) = sqlx::query(
            "SELECT * FROM discovery_revisions WHERE project_id=$1 AND approved_at IS NOT NULL
             ORDER BY counter DESC LIMIT 1",
        )
        .bind(project_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        {
            let existing = map_revision(&row)?;
            if existing.digest == digest {
                tx.commit().await.map_err(db_err)?;
                return Ok((existing, false));
            }
        }
        let counter: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(counter), 0) + 1 FROM discovery_revisions WHERE project_id=$1",
        )
        .bind(project_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        let revision = new_revision(
            project_id,
            counter,
            working_set,
            approved_by,
            Some(approved_by),
        );
        insert_revision(&mut tx, &revision).await?;
        tx.commit().await.map_err(db_err)?;
        Ok((revision, true))
    }

    /// Reads one immutable discovery snapshot by its project-local counter.
    pub async fn get_discovery_revision(
        &self,
        project_id: ProjectId,
        counter: i64,
    ) -> Result<Option<DiscoveryRevision>> {
        let row = sqlx::query(
            "SELECT r.* FROM discovery_revisions r JOIN projects p ON p.id=r.project_id
             WHERE r.project_id=$1 AND r.counter=$2 AND p.deleted_at IS NULL",
        )
        .bind(project_id)
        .bind(counter)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.map(|row| map_revision(&row)).transpose()
    }

    /// Lists a project's immutable revisions newest first.
    pub async fn list_discovery_revisions(
        &self,
        project_id: ProjectId,
    ) -> Result<Vec<DiscoveryRevision>> {
        let rows = sqlx::query(
            "SELECT r.* FROM discovery_revisions r JOIN projects p ON p.id=r.project_id
             WHERE r.project_id=$1 AND p.deleted_at IS NULL ORDER BY r.counter DESC",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(map_revision).collect()
    }

    /// Applies discovery mutations atomically; any invalid operation rolls back the batch.
    pub async fn apply_discovery_batch(
        &self,
        operations: &[DiscoveryBatchOperation],
    ) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        self.apply_discovery_batch_in_tx(&mut tx, operations, None)
            .await?;
        tx.commit().await.map_err(db_err)
    }

    pub(super) async fn apply_discovery_batch_in_tx(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        operations: &[DiscoveryBatchOperation],
        actor: Option<&str>,
    ) -> Result<Vec<crate::domain::DecisionProducedReference>> {
        let mut produced = Vec::new();
        for (index, operation) in operations.iter().enumerate() {
            let result: Result<()> = async {
            match operation {
                DiscoveryBatchOperation::CreatePersona(persona) => {
                    let mut persona = persona.clone();
                    if let Some(actor) = actor { persona.created_by = actor.into(); persona.updated_by = actor.into(); }
                    if persona.version != 1 || persona.archived_at.is_some() {
                        return Err(Error::InvalidRequest(
                            "new personas must start live at version one".into(),
                        ));
                    }
                    validate_persona(
                        &persona.name,
                        &persona.role,
                        &persona.goals,
                        &persona.pains,
                        &persona.constraints,
                    )?;
                    enforce_persona_limit(
                        tx,
                        persona.org_id,
                        self.discovery_limits.max_personas_per_org(),
                    )
                    .await?;
                    insert_persona(tx, &persona).await?;
                    produced.push(crate::domain::DecisionProducedReference::DiscoveryEntity { kind: crate::domain::DiscoveryEntityKind::Persona, id: persona.id });
                }
                DiscoveryBatchOperation::UpdatePersona {
                    org_id,
                    persona_id,
                    base_version,
                    content,
                    updated_by,
                } => {
                    update_persona(
                        tx,
                        *org_id,
                        *persona_id,
                        *base_version,
                        content,
                        actor.unwrap_or(updated_by),
                    )
                    .await?;
                    produced.push(crate::domain::DecisionProducedReference::DiscoveryEntity { kind: crate::domain::DiscoveryEntityKind::Persona, id: *persona_id });
                }
                DiscoveryBatchOperation::ArchivePersona {
                    org_id,
                    persona_id,
                    archived_by,
                } => {
                    archive_persona(tx, *org_id, *persona_id, actor.unwrap_or(archived_by)).await?;
                    produced.push(crate::domain::DecisionProducedReference::DiscoveryEntity { kind: crate::domain::DiscoveryEntityKind::Persona, id: *persona_id });
                }
                DiscoveryBatchOperation::AttachPersona {
                    project_id,
                    persona_id,
                    version,
                } => {
                    attach_persona(tx, *project_id, *persona_id, *version).await?;
                    produced.push(crate::domain::DecisionProducedReference::DiscoveryEntity { kind: crate::domain::DiscoveryEntityKind::Persona, id: *persona_id });
                }
                DiscoveryBatchOperation::DetachPersona {
                    project_id,
                    persona_id,
                } => {
                    detach_persona(tx, *project_id, *persona_id).await?;
                    produced.push(crate::domain::DecisionProducedReference::DiscoveryEntity { kind: crate::domain::DiscoveryEntityKind::Persona, id: *persona_id });
                }
                DiscoveryBatchOperation::CreateStory {
                    project_id,
                    content,
                    created_by,
                } => {
                    validate_story(content)?;
                    lock_live_project(tx, *project_id).await?;
                    ensure_roster_persona(tx, *project_id, content.persona_id).await?;
                    enforce_project_limit(
                        tx,
                        *project_id,
                        ProjectLimit::Stories,
                        self.discovery_limits.max_stories_per_project(),
                        crate::config::MAX_STORIES_PER_PROJECT_ENV,
                    )
                    .await?;
                    let now = crate::domain::now();
                    let id = Uuid::new_v4();
                    sqlx::query("INSERT INTO user_stories (id, project_id, persona_id, title, as_a, i_want, so_that, acceptance_criteria, priority, created_by, updated_by, created_at, updated_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$10,$11,$11)")
                        .bind(id).bind(project_id).bind(content.persona_id).bind(&content.title).bind(&content.as_a).bind(&content.i_want).bind(&content.so_that).bind(Json(&content.acceptance_criteria)).bind(content.priority.as_str()).bind(actor.unwrap_or(created_by)).bind(now).execute(&mut **tx).await.map_err(db_err)?;
                    produced.push(crate::domain::DecisionProducedReference::DiscoveryEntity { kind: crate::domain::DiscoveryEntityKind::Story, id });
                }
                DiscoveryBatchOperation::UpdateStory {
                    project_id,
                    story_id,
                    content,
                    updated_by,
                } => {
                    validate_story(content)?;
                    lock_live_project(tx, *project_id).await?;
                    ensure_roster_persona(tx, *project_id, content.persona_id).await?;
                    let result = sqlx::query("UPDATE user_stories SET persona_id=$3,title=$4,as_a=$5,i_want=$6,so_that=$7,acceptance_criteria=$8,priority=$9,updated_by=$10,updated_at=$11 WHERE project_id=$1 AND id=$2 AND archived_at IS NULL")
                        .bind(project_id).bind(story_id).bind(content.persona_id).bind(&content.title).bind(&content.as_a).bind(&content.i_want).bind(&content.so_that).bind(Json(&content.acceptance_criteria)).bind(content.priority.as_str()).bind(actor.unwrap_or(updated_by)).bind(crate::domain::now()).execute(&mut **tx).await.map_err(db_err)?;
                    if result.rows_affected() == 0 {
                        return Err(Error::UserStoryNotFound(*story_id));
                    }
                    produced.push(crate::domain::DecisionProducedReference::DiscoveryEntity { kind: crate::domain::DiscoveryEntityKind::Story, id: *story_id });
                }
                DiscoveryBatchOperation::ArchiveStory {
                    project_id,
                    story_id,
                    archived_by,
                } => {
                    let result = sqlx::query("UPDATE user_stories SET archived_at=$3,updated_at=$3,updated_by=$4 WHERE project_id=$1 AND id=$2 AND archived_at IS NULL AND EXISTS (SELECT 1 FROM projects p WHERE p.id=$1 AND p.deleted_at IS NULL)")
                        .bind(project_id).bind(story_id).bind(crate::domain::now()).bind(actor.unwrap_or(archived_by)).execute(&mut **tx).await.map_err(db_err)?;
                    if result.rows_affected() == 0 {
                        return Err(Error::UserStoryNotFound(*story_id));
                    }
                    produced.push(crate::domain::DecisionProducedReference::DiscoveryEntity { kind: crate::domain::DiscoveryEntityKind::Story, id: *story_id });
                }
                DiscoveryBatchOperation::CreateJob {
                    project_id,
                    content,
                    created_by,
                } => {
                    validate_job(content)?;
                    lock_live_project(tx, *project_id).await?;
                    if let Some(persona_id) = content.persona_id {
                        ensure_roster_persona(tx, *project_id, persona_id).await?;
                    }
                    enforce_project_limit(
                        tx,
                        *project_id,
                        ProjectLimit::Jobs,
                        self.discovery_limits.max_jobs_per_project(),
                        crate::config::MAX_JOBS_PER_PROJECT_ENV,
                    )
                    .await?;
                    let now = crate::domain::now();
                    let id = Uuid::new_v4();
                    sqlx::query("INSERT INTO jobs (id,project_id,persona_id,situation,motivation,outcome,workaround,created_by,updated_by,created_at,updated_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$8,$9,$9)")
                        .bind(id).bind(project_id).bind(content.persona_id).bind(&content.situation).bind(&content.motivation).bind(&content.outcome).bind(&content.workaround).bind(actor.unwrap_or(created_by)).bind(now).execute(&mut **tx).await.map_err(db_err)?;
                    produced.push(crate::domain::DecisionProducedReference::DiscoveryEntity { kind: crate::domain::DiscoveryEntityKind::Job, id });
                }
                DiscoveryBatchOperation::UpdateJob {
                    project_id,
                    job_id,
                    content,
                    updated_by,
                } => {
                    validate_job(content)?;
                    lock_live_project(tx, *project_id).await?;
                    if let Some(persona_id) = content.persona_id {
                        ensure_roster_persona(tx, *project_id, persona_id).await?;
                    }
                    let result = sqlx::query("UPDATE jobs SET persona_id=$3,situation=$4,motivation=$5,outcome=$6,workaround=$7,updated_by=$8,updated_at=$9 WHERE project_id=$1 AND id=$2 AND archived_at IS NULL")
                        .bind(project_id).bind(job_id).bind(content.persona_id).bind(&content.situation).bind(&content.motivation).bind(&content.outcome).bind(&content.workaround).bind(actor.unwrap_or(updated_by)).bind(crate::domain::now()).execute(&mut **tx).await.map_err(db_err)?;
                    if result.rows_affected() == 0 {
                        return Err(Error::JobNotFound(*job_id));
                    }
                    produced.push(crate::domain::DecisionProducedReference::DiscoveryEntity { kind: crate::domain::DiscoveryEntityKind::Job, id: *job_id });
                }
                DiscoveryBatchOperation::ArchiveJob {
                    project_id,
                    job_id,
                    archived_by,
                } => {
                    let result = sqlx::query("UPDATE jobs SET archived_at=$3,updated_at=$3,updated_by=$4 WHERE project_id=$1 AND id=$2 AND archived_at IS NULL AND EXISTS (SELECT 1 FROM projects p WHERE p.id=$1 AND p.deleted_at IS NULL)")
                        .bind(project_id).bind(job_id).bind(crate::domain::now()).bind(actor.unwrap_or(archived_by)).execute(&mut **tx).await.map_err(db_err)?;
                    if result.rows_affected() == 0 {
                        return Err(Error::JobNotFound(*job_id));
                    }
                    produced.push(crate::domain::DecisionProducedReference::DiscoveryEntity { kind: crate::domain::DiscoveryEntityKind::Job, id: *job_id });
                }
            }
            Ok(())
            }.await;
            if let Err(source) = result {
                return Err(Error::DiscoveryBatchOperation {
                    index,
                    source: Box::new(source),
                });
            }
        }
        let mut unique = std::collections::HashSet::new();
        produced.retain(|reference| unique.insert(reference.clone()));
        Ok(produced)
    }

    /// Creates a live persona at version one and records the creator on its first version.
    pub async fn create_persona(
        &self,
        org_id: Uuid,
        content: PersonaContent,
        created_by: &str,
        origin: Origin,
    ) -> Result<Persona> {
        let at = crate::domain::now();
        let persona = Persona {
            id: Uuid::new_v4(),
            org_id,
            name: content.name,
            role: content.role,
            goals: content.goals,
            pains: content.pains,
            constraints: content.constraints,
            version: 1,
            origin,
            created_by: created_by.into(),
            updated_by: created_by.into(),
            created_at: at,
            updated_at: at,
            archived_at: None,
        };
        self.apply_discovery_batch(&[DiscoveryBatchOperation::CreatePersona(persona.clone())])
            .await
            .map_err(unbatch_error)?;
        Ok(persona)
    }

    /// Reads a live persona only from the requested organization.
    pub async fn get_persona(&self, org_id: Uuid, id: PersonaId) -> Result<Option<Persona>> {
        let row = sqlx::query(
            "SELECT * FROM personas WHERE org_id = $1 AND id = $2 AND archived_at IS NULL",
        )
        .bind(org_id)
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.map(|row| map_persona(&row)).transpose()
    }

    /// Lists live personas for an organization in name order.
    pub async fn list_personas(&self, org_id: Uuid) -> Result<Vec<Persona>> {
        let rows = sqlx::query(
            "SELECT * FROM personas WHERE org_id = $1 AND archived_at IS NULL ORDER BY name, id",
        )
        .bind(org_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(map_persona).collect()
    }

    pub async fn search_personas(
        &self,
        org_id: Uuid,
        query: Option<&str>,
        include_archived: bool,
        limit: i64,
    ) -> Result<Vec<Persona>> {
        let query = query.map(|value| {
            let escaped = value
                .trim()
                .to_lowercase()
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            format!("%{escaped}%")
        });
        let rows = sqlx::query(
            "SELECT * FROM personas WHERE org_id=$1
             AND ($2 OR archived_at IS NULL)
             AND ($3::text IS NULL OR lower(name) LIKE $3 ESCAPE '\\' OR lower(role) LIKE $3 ESCAPE '\\')
             ORDER BY name, id LIMIT $4",
        )
        .bind(org_id)
        .bind(include_archived)
        .bind(query)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(map_persona).collect()
    }

    /// Reads one immutable persona version, including for an archived persona.
    pub async fn get_persona_version(
        &self,
        org_id: Uuid,
        id: PersonaId,
        version: i32,
    ) -> Result<Option<PersonaVersion>> {
        let row = sqlx::query(
            "SELECT v.* FROM persona_versions v JOIN personas p ON p.id = v.persona_id
             WHERE p.org_id = $1 AND v.persona_id = $2 AND v.version = $3",
        )
        .bind(org_id)
        .bind(id)
        .bind(version)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.map(|row| map_persona_version(&row)).transpose()
    }

    /// Creates a new immutable version when `base_version` matches the current version.
    pub async fn update_persona(
        &self,
        org_id: Uuid,
        id: PersonaId,
        base_version: i32,
        content: PersonaContent,
        updated_by: &str,
    ) -> Result<Persona> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        update_persona(&mut tx, org_id, id, base_version, &content, updated_by).await?;
        let row = sqlx::query(
            "SELECT * FROM personas WHERE org_id = $1 AND id = $2 AND archived_at IS NULL",
        )
        .bind(org_id)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .ok_or(Error::PersonaNotFound(id))?;
        let persona = map_persona(&row)?;
        tx.commit().await.map_err(db_err)?;
        Ok(persona)
    }

    /// Archives a persona unless a live project still has it on its roster.
    pub async fn archive_persona(
        &self,
        org_id: Uuid,
        id: PersonaId,
        archived_by: &str,
    ) -> Result<Persona> {
        self.apply_discovery_batch(&[DiscoveryBatchOperation::ArchivePersona {
            org_id,
            persona_id: id,
            archived_by: archived_by.into(),
        }])
        .await
        .map_err(unbatch_error)?;
        self.get_persona_any(org_id, id)
            .await?
            .filter(|persona| persona.archived_at.is_some())
            .ok_or(Error::PersonaNotFound(id))
    }

    async fn get_persona_any(&self, org_id: Uuid, id: PersonaId) -> Result<Option<Persona>> {
        let row = sqlx::query("SELECT * FROM personas WHERE org_id = $1 AND id = $2")
            .bind(org_id)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        row.map(|row| map_persona(&row)).transpose()
    }

    /// Pins an org persona to a project's roster at the requested version.
    pub async fn attach_persona(
        &self,
        project_id: ProjectId,
        persona_id: PersonaId,
        version: Option<i32>,
    ) -> Result<(RosterEntry, bool)> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let created = attach_persona(&mut tx, project_id, persona_id, version).await?;
        let row = sqlx::query(
            "SELECT r.project_id, r.persona_id, r.persona_version, r.attached_at, p.*,
                    pv.name AS pinned_name, pv.role AS pinned_role, pv.goals AS pinned_goals,
                    pv.pains AS pinned_pains, pv.constraints AS pinned_constraints,
                    pv.origin AS pinned_origin, pv.updated_by AS pinned_updated_by,
                    pv.created_at AS pinned_created_at
             FROM project_roster r JOIN personas p ON p.id = r.persona_id
             JOIN persona_versions pv ON pv.persona_id = r.persona_id AND pv.version = r.persona_version
             WHERE r.project_id = $1 AND r.persona_id = $2",
        )
        .bind(project_id)
        .bind(persona_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .ok_or(Error::RosterEntryNotFound {
            project_id,
            persona_id,
        })?;
        let entry = map_roster_entry(&row)?;
        tx.commit().await.map_err(db_err)?;
        Ok((entry, created))
    }

    /// Reads a roster entry with content from the pinned persona version.
    pub async fn get_roster_entry(
        &self,
        project_id: ProjectId,
        persona_id: PersonaId,
    ) -> Result<Option<RosterEntry>> {
        let row = sqlx::query(
            "SELECT r.project_id, r.persona_id, r.persona_version, r.attached_at, p.*,
                    pv.name AS pinned_name, pv.role AS pinned_role, pv.goals AS pinned_goals,
                    pv.pains AS pinned_pains, pv.constraints AS pinned_constraints,
                    pv.origin AS pinned_origin, pv.updated_by AS pinned_updated_by,
                    pv.created_at AS pinned_created_at
             FROM project_roster r JOIN personas p ON p.id = r.persona_id
             JOIN persona_versions pv ON pv.persona_id = r.persona_id AND pv.version = r.persona_version
             WHERE r.project_id = $1 AND r.persona_id = $2",
        )
        .bind(project_id)
        .bind(persona_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.map(|row| map_roster_entry(&row)).transpose()
    }

    /// Lists a project's roster with each entry's pinned persona content.
    pub async fn list_project_roster(&self, project_id: ProjectId) -> Result<Vec<RosterEntry>> {
        let rows = sqlx::query(
            "SELECT r.project_id, r.persona_id, r.persona_version, r.attached_at, p.*,
                    pv.name AS pinned_name, pv.role AS pinned_role, pv.goals AS pinned_goals,
                    pv.pains AS pinned_pains, pv.constraints AS pinned_constraints,
                    pv.origin AS pinned_origin, pv.updated_by AS pinned_updated_by,
                    pv.created_at AS pinned_created_at
             FROM project_roster r JOIN personas p ON p.id = r.persona_id
             JOIN persona_versions pv ON pv.persona_id = r.persona_id AND pv.version = r.persona_version
             WHERE r.project_id = $1 ORDER BY p.name, p.id",
        )
        .bind(project_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(map_roster_entry).collect()
    }

    /// Detaches a persona unless a live story or job still references it.
    pub async fn detach_persona(&self, project_id: ProjectId, persona_id: PersonaId) -> Result<()> {
        self.apply_discovery_batch(&[DiscoveryBatchOperation::DetachPersona {
            project_id,
            persona_id,
        }])
        .await
        .map_err(unbatch_error)?;
        Ok(())
    }

    /// Creates a live story when its persona is pinned to the live project roster.
    pub async fn create_user_story(
        &self,
        project_id: ProjectId,
        content: UserStoryContent,
        created_by: &str,
    ) -> Result<UserStory> {
        validate_story(&content)?;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        lock_live_project(&mut tx, project_id).await?;
        ensure_roster_persona(&mut tx, project_id, content.persona_id).await?;
        enforce_project_limit(
            &mut tx,
            project_id,
            ProjectLimit::Stories,
            self.discovery_limits.max_stories_per_project(),
            crate::config::MAX_STORIES_PER_PROJECT_ENV,
        )
        .await?;
        let now = crate::domain::now();
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO user_stories (id, project_id, persona_id, title, as_a, i_want,
             so_that, acceptance_criteria, priority, created_by, updated_by, created_at, updated_at)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$10,$11,$11)",
        )
        .bind(id)
        .bind(project_id)
        .bind(content.persona_id)
        .bind(&content.title)
        .bind(&content.as_a)
        .bind(&content.i_want)
        .bind(&content.so_that)
        .bind(Json(&content.acceptance_criteria))
        .bind(content.priority.as_str())
        .bind(created_by)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        let row = sqlx::query("SELECT * FROM user_stories WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
        let story = map_user_story(&row)?;
        tx.commit().await.map_err(db_err)?;
        Ok(story)
    }

    /// Lists live stories in canonical priority and title order.
    pub async fn list_user_stories(&self, project_id: ProjectId) -> Result<Vec<UserStory>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        ensure_live_project(&mut tx, project_id).await?;
        let rows = sqlx::query(
            "SELECT * FROM user_stories WHERE project_id=$1 AND archived_at IS NULL
             ORDER BY CASE priority WHEN 'must' THEN 0 WHEN 'should' THEN 1 ELSE 2 END, title, id",
        )
        .bind(project_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let stories = rows.iter().map(map_user_story).collect();
        tx.commit().await.map_err(db_err)?;
        stories
    }

    /// Replaces a live story after checking its persona remains on the roster.
    pub async fn update_user_story(
        &self,
        project_id: ProjectId,
        id: UserStoryId,
        content: UserStoryContent,
        updated_by: &str,
    ) -> Result<UserStory> {
        validate_story(&content)?;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        lock_live_project(&mut tx, project_id).await?;
        ensure_roster_persona(&mut tx, project_id, content.persona_id).await?;
        let exists = sqlx::query(
            "SELECT id FROM user_stories WHERE project_id=$1 AND id=$2 AND archived_at IS NULL FOR UPDATE",
        )
        .bind(project_id)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        if exists.is_none() {
            return Err(Error::UserStoryNotFound(id));
        }
        let now = crate::domain::now();
        sqlx::query(
            "UPDATE user_stories SET persona_id=$3, title=$4, as_a=$5, i_want=$6, so_that=$7,
             acceptance_criteria=$8, priority=$9, updated_by=$10, updated_at=$11
             WHERE project_id=$1 AND id=$2",
        )
        .bind(project_id)
        .bind(id)
        .bind(content.persona_id)
        .bind(&content.title)
        .bind(&content.as_a)
        .bind(&content.i_want)
        .bind(&content.so_that)
        .bind(Json(&content.acceptance_criteria))
        .bind(content.priority.as_str())
        .bind(updated_by)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        let row = sqlx::query("SELECT * FROM user_stories WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
        let story = map_user_story(&row)?;
        tx.commit().await.map_err(db_err)?;
        Ok(story)
    }

    /// Soft-archives a live story and keeps its row for old revisions.
    pub async fn archive_user_story(
        &self,
        project_id: ProjectId,
        id: UserStoryId,
        archived_by: &str,
    ) -> Result<()> {
        let now = crate::domain::now();
        let result = sqlx::query(
            "UPDATE user_stories SET archived_at=$3, updated_at=$3, updated_by=$4
             WHERE project_id=$1 AND id=$2 AND archived_at IS NULL
             AND EXISTS (SELECT 1 FROM projects p WHERE p.id=$1 AND p.deleted_at IS NULL)",
        )
        .bind(project_id)
        .bind(id)
        .bind(now)
        .bind(archived_by)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if result.rows_affected() == 0 {
            return Err(story_or_project_not_found(&self.pool, project_id, id).await?);
        }
        Ok(())
    }

    /// Creates a live job, requiring an optional persona to be on the roster.
    pub async fn create_job(
        &self,
        project_id: ProjectId,
        content: JobContent,
        created_by: &str,
    ) -> Result<Job> {
        validate_job(&content)?;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        lock_live_project(&mut tx, project_id).await?;
        if let Some(persona_id) = content.persona_id {
            ensure_roster_persona(&mut tx, project_id, persona_id).await?;
        }
        enforce_project_limit(
            &mut tx,
            project_id,
            ProjectLimit::Jobs,
            self.discovery_limits.max_jobs_per_project(),
            crate::config::MAX_JOBS_PER_PROJECT_ENV,
        )
        .await?;
        let now = crate::domain::now();
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO jobs (id, project_id, persona_id, situation, motivation, outcome,
             workaround, created_by, updated_by, created_at, updated_at)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$8,$9,$9)",
        )
        .bind(id)
        .bind(project_id)
        .bind(content.persona_id)
        .bind(&content.situation)
        .bind(&content.motivation)
        .bind(&content.outcome)
        .bind(&content.workaround)
        .bind(created_by)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        let row = sqlx::query("SELECT * FROM jobs WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
        let job = map_job(&row)?;
        tx.commit().await.map_err(db_err)?;
        Ok(job)
    }

    /// Lists live jobs in canonical persona and situation order.
    pub async fn list_jobs(&self, project_id: ProjectId) -> Result<Vec<Job>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        ensure_live_project(&mut tx, project_id).await?;
        let rows = sqlx::query(
            "SELECT * FROM jobs WHERE project_id=$1 AND archived_at IS NULL
             ORDER BY persona_id NULLS FIRST, situation, id",
        )
        .bind(project_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let jobs = rows.iter().map(map_job).collect();
        tx.commit().await.map_err(db_err)?;
        jobs
    }

    /// Replaces a live job after checking its optional persona remains on the roster.
    pub async fn update_job(
        &self,
        project_id: ProjectId,
        id: JobId,
        content: JobContent,
        updated_by: &str,
    ) -> Result<Job> {
        validate_job(&content)?;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        lock_live_project(&mut tx, project_id).await?;
        if let Some(persona_id) = content.persona_id {
            ensure_roster_persona(&mut tx, project_id, persona_id).await?;
        }
        let exists = sqlx::query(
            "SELECT id FROM jobs WHERE project_id=$1 AND id=$2 AND archived_at IS NULL FOR UPDATE",
        )
        .bind(project_id)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        if exists.is_none() {
            return Err(Error::JobNotFound(id));
        }
        let now = crate::domain::now();
        sqlx::query(
            "UPDATE jobs SET persona_id=$3, situation=$4, motivation=$5, outcome=$6,
             workaround=$7, updated_by=$8, updated_at=$9 WHERE project_id=$1 AND id=$2",
        )
        .bind(project_id)
        .bind(id)
        .bind(content.persona_id)
        .bind(&content.situation)
        .bind(&content.motivation)
        .bind(&content.outcome)
        .bind(&content.workaround)
        .bind(updated_by)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        let row = sqlx::query("SELECT * FROM jobs WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
        let job = map_job(&row)?;
        tx.commit().await.map_err(db_err)?;
        Ok(job)
    }

    /// Soft-archives a live job and keeps its row for old revisions.
    pub async fn archive_job(
        &self,
        project_id: ProjectId,
        id: JobId,
        archived_by: &str,
    ) -> Result<()> {
        let now = crate::domain::now();
        let result = sqlx::query(
            "UPDATE jobs SET archived_at=$3, updated_at=$3, updated_by=$4
             WHERE project_id=$1 AND id=$2 AND archived_at IS NULL
             AND EXISTS (SELECT 1 FROM projects p WHERE p.id=$1 AND p.deleted_at IS NULL)",
        )
        .bind(project_id)
        .bind(id)
        .bind(now)
        .bind(archived_by)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        if result.rows_affected() == 0 {
            return Err(job_or_project_not_found(&self.pool, project_id, id).await?);
        }
        Ok(())
    }
}

fn validate_story(content: &UserStoryContent) -> Result<()> {
    for (field, value) in [
        ("title", content.title.as_str()),
        ("as_a", content.as_a.as_str()),
        ("i_want", content.i_want.as_str()),
        ("so_that", content.so_that.as_str()),
    ] {
        if value.chars().any(char::is_control) {
            return Err(Error::InvalidRequest(format!(
                "story {field} must not contain control characters"
            )));
        }
    }
    if content
        .acceptance_criteria
        .iter()
        .any(|value| value.chars().any(char::is_control))
    {
        return Err(Error::InvalidRequest(
            "story acceptance_criteria must not contain control characters".into(),
        ));
    }
    let non_empty = |value: &str| !value.trim().is_empty();
    if content.title.chars().count() > 120 || !non_empty(&content.title) {
        return Err(Error::InvalidRequest(
            "story title must be non-empty and at most 120 characters".into(),
        ));
    }
    for (field, value) in [
        ("as_a", content.as_a.as_str()),
        ("i_want", content.i_want.as_str()),
        ("so_that", content.so_that.as_str()),
    ] {
        if !non_empty(value) {
            return Err(Error::InvalidRequest(format!(
                "story {field} must be non-empty"
            )));
        }
    }
    if content.acceptance_criteria.is_empty()
        || content
            .acceptance_criteria
            .iter()
            .any(|value| !non_empty(value))
    {
        return Err(Error::InvalidRequest(
            "story acceptance_criteria must contain a non-empty criterion".into(),
        ));
    }
    Ok(())
}

fn validate_job(content: &JobContent) -> Result<()> {
    for (field, value) in [
        ("situation", content.situation.as_str()),
        ("motivation", content.motivation.as_str()),
        ("outcome", content.outcome.as_str()),
    ] {
        if value.chars().any(char::is_control) {
            return Err(Error::InvalidRequest(format!(
                "job {field} must not contain control characters"
            )));
        }
        if value.trim().is_empty() {
            return Err(Error::InvalidRequest(format!(
                "job {field} must be non-empty"
            )));
        }
    }
    if content
        .workaround
        .as_deref()
        .is_some_and(|value| value.chars().any(char::is_control))
    {
        return Err(Error::InvalidRequest(
            "job workaround must not contain control characters".into(),
        ));
    }
    Ok(())
}

async fn lock_live_project(
    tx: &mut Transaction<'_, Postgres>,
    project_id: ProjectId,
) -> Result<()> {
    let exists =
        sqlx::query("SELECT id FROM projects WHERE id=$1 AND deleted_at IS NULL FOR NO KEY UPDATE")
            .bind(project_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;
    if exists.is_none() {
        return Err(Error::ProjectNotFound(project_id));
    }
    Ok(())
}

async fn ensure_live_project(
    tx: &mut Transaction<'_, Postgres>,
    project_id: ProjectId,
) -> Result<()> {
    let exists = sqlx::query("SELECT id FROM projects WHERE id=$1 AND deleted_at IS NULL")
        .bind(project_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_err)?;
    if exists.is_none() {
        return Err(Error::ProjectNotFound(project_id));
    }
    Ok(())
}

async fn ensure_roster_persona(
    tx: &mut Transaction<'_, Postgres>,
    project_id: ProjectId,
    persona_id: PersonaId,
) -> Result<()> {
    let on_roster = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (
           SELECT 1 FROM projects p
           JOIN project_roster r ON r.project_id=p.id
           JOIN personas persona ON persona.id=r.persona_id
           WHERE p.id=$1 AND p.deleted_at IS NULL AND persona.id=$2
             AND persona.org_id=p.org_id AND persona.archived_at IS NULL
         )",
    )
    .bind(project_id)
    .bind(persona_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)?;
    if !on_roster {
        return Err(Error::Conflict(
            "persona must be on the project's organization roster".into(),
        ));
    }
    Ok(())
}

async fn enforce_persona_limit(
    tx: &mut Transaction<'_, Postgres>,
    org_id: Uuid,
    limit: usize,
) -> Result<()> {
    let org =
        sqlx::query("SELECT id FROM orgs WHERE id=$1 AND deleted_at IS NULL FOR NO KEY UPDATE")
            .bind(org_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;
    if org.is_none() {
        return Err(Error::OrgNotFound(org_id));
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM personas WHERE org_id=$1 AND archived_at IS NULL")
            .bind(org_id)
            .fetch_one(&mut **tx)
            .await
            .map_err(db_err)?;
    if count >= i64::try_from(limit).unwrap_or(i64::MAX) {
        return Err(Error::Conflict(format!(
            "{} limit of {limit} reached",
            crate::config::MAX_PERSONAS_PER_ORG_ENV
        )));
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum ProjectLimit {
    Stories,
    Jobs,
}

async fn enforce_project_limit(
    tx: &mut Transaction<'_, Postgres>,
    project_id: ProjectId,
    limit_kind: ProjectLimit,
    limit: usize,
    variable: &'static str,
) -> Result<()> {
    let count: i64 = match limit_kind {
        ProjectLimit::Stories => sqlx::query_scalar(
            "SELECT count(*) FROM user_stories WHERE project_id=$1 AND archived_at IS NULL",
        )
        .bind(project_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_err)?,
        ProjectLimit::Jobs => sqlx::query_scalar(
            "SELECT count(*) FROM jobs WHERE project_id=$1 AND archived_at IS NULL",
        )
        .bind(project_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_err)?,
    };
    if count >= i64::try_from(limit).unwrap_or(i64::MAX) {
        return Err(Error::Conflict(format!(
            "{variable} limit of {limit} reached"
        )));
    }
    Ok(())
}

async fn story_or_project_not_found(
    pool: &PgPool,
    project_id: ProjectId,
    story_id: UserStoryId,
) -> Result<Error> {
    let live_project: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM projects WHERE id=$1 AND deleted_at IS NULL)",
    )
    .bind(project_id)
    .fetch_one(pool)
    .await
    .map_err(db_err)?;
    Ok(if live_project {
        Error::UserStoryNotFound(story_id)
    } else {
        Error::ProjectNotFound(project_id)
    })
}

async fn job_or_project_not_found(
    pool: &PgPool,
    project_id: ProjectId,
    job_id: JobId,
) -> Result<Error> {
    let live_project: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM projects WHERE id=$1 AND deleted_at IS NULL)",
    )
    .bind(project_id)
    .fetch_one(pool)
    .await
    .map_err(db_err)?;
    Ok(if live_project {
        Error::JobNotFound(job_id)
    } else {
        Error::ProjectNotFound(project_id)
    })
}

fn map_user_story(row: &PgRow) -> Result<UserStory> {
    let priority: String = row.try_get("priority").map_err(db_err)?;
    Ok(UserStory {
        id: row.try_get("id").map_err(db_err)?,
        project_id: row.try_get("project_id").map_err(db_err)?,
        persona_id: row.try_get("persona_id").map_err(db_err)?,
        title: row.try_get("title").map_err(db_err)?,
        as_a: row.try_get("as_a").map_err(db_err)?,
        i_want: row.try_get("i_want").map_err(db_err)?,
        so_that: row.try_get("so_that").map_err(db_err)?,
        acceptance_criteria: row
            .try_get::<Json<Vec<String>>, _>("acceptance_criteria")
            .map_err(db_err)?
            .0,
        priority: Priority::parse(&priority)
            .ok_or_else(|| Error::Store(format!("unknown story priority {priority:?}")))?,
        created_by: row.try_get("created_by").map_err(db_err)?,
        updated_by: row.try_get("updated_by").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
        archived_at: row.try_get("archived_at").map_err(db_err)?,
    })
}

fn map_job(row: &PgRow) -> Result<Job> {
    Ok(Job {
        id: row.try_get("id").map_err(db_err)?,
        project_id: row.try_get("project_id").map_err(db_err)?,
        persona_id: row.try_get("persona_id").map_err(db_err)?,
        situation: row.try_get("situation").map_err(db_err)?,
        motivation: row.try_get("motivation").map_err(db_err)?,
        outcome: row.try_get("outcome").map_err(db_err)?,
        workaround: row.try_get("workaround").map_err(db_err)?,
        created_by: row.try_get("created_by").map_err(db_err)?,
        updated_by: row.try_get("updated_by").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
        archived_at: row.try_get("archived_at").map_err(db_err)?,
    })
}

async fn insert_persona(tx: &mut Transaction<'_, Postgres>, persona: &Persona) -> Result<()> {
    let result = sqlx::query(
        "INSERT INTO personas (id, org_id, name, role, goals, pains, constraints, version, origin,
         created_by, updated_by, created_at, updated_at, archived_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)",
    )
    .bind(persona.id)
    .bind(persona.org_id)
    .bind(&persona.name)
    .bind(&persona.role)
    .bind(Json(&persona.goals))
    .bind(Json(&persona.pains))
    .bind(Json(&persona.constraints))
    .bind(persona.version)
    .bind(persona.origin.as_str())
    .bind(&persona.created_by)
    .bind(&persona.updated_by)
    .bind(persona.created_at)
    .bind(persona.updated_at)
    .bind(persona.archived_at)
    .execute(&mut **tx)
    .await;
    if let Err(error) = result {
        if error
            .as_database_error()
            .and_then(|database| database.code())
            .as_deref()
            == Some("23505")
        {
            return Err(Error::Conflict(format!(
                "persona id {} already exists",
                persona.id
            )));
        }
        return Err(db_err(error));
    }
    sqlx::query(
        "INSERT INTO persona_versions (persona_id, version, name, role, goals, pains, constraints,
         origin, created_by, updated_by, created_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(persona.id)
    .bind(persona.version)
    .bind(&persona.name)
    .bind(&persona.role)
    .bind(Json(&persona.goals))
    .bind(Json(&persona.pains))
    .bind(Json(&persona.constraints))
    .bind(persona.origin.as_str())
    .bind(&persona.created_by)
    .bind(&persona.updated_by)
    .bind(persona.created_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn update_persona(
    tx: &mut Transaction<'_, Postgres>,
    org_id: Uuid,
    id: PersonaId,
    base_version: i32,
    content: &PersonaContent,
    updated_by: &str,
) -> Result<()> {
    validate_persona(
        &content.name,
        &content.role,
        &content.goals,
        &content.pains,
        &content.constraints,
    )?;
    let current_row = sqlx::query(
        "SELECT * FROM personas WHERE org_id = $1 AND id = $2 AND archived_at IS NULL FOR UPDATE",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    let Some(current_row) = current_row else {
        return Err(Error::PersonaNotFound(id));
    };
    let current = map_persona(&current_row)?;
    if current.version != base_version {
        return Err(Error::PersonaConflict {
            current: Box::new(current),
        });
    }
    let version = current.version + 1;
    let now = crate::domain::now();
    sqlx::query(
        "INSERT INTO persona_versions (persona_id, version, name, role, goals, pains, constraints,
         origin, created_by, updated_by, created_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(id)
    .bind(version)
    .bind(&content.name)
    .bind(&content.role)
    .bind(Json(&content.goals))
    .bind(Json(&content.pains))
    .bind(Json(&content.constraints))
    .bind(current.origin.as_str())
    .bind(updated_by)
    .bind(updated_by)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    sqlx::query(
        "UPDATE personas SET name=$3, role=$4, goals=$5, pains=$6, constraints=$7, version=$8,
         updated_by=$9, updated_at=$10 WHERE org_id=$1 AND id=$2",
    )
    .bind(org_id)
    .bind(id)
    .bind(&content.name)
    .bind(&content.role)
    .bind(Json(&content.goals))
    .bind(Json(&content.pains))
    .bind(Json(&content.constraints))
    .bind(version)
    .bind(updated_by)
    .bind(now)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn archive_persona(
    tx: &mut Transaction<'_, Postgres>,
    org_id: Uuid,
    id: PersonaId,
    archived_by: &str,
) -> Result<()> {
    let locked = sqlx::query(
        "SELECT id FROM personas WHERE org_id=$1 AND id=$2 AND archived_at IS NULL FOR UPDATE",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    if locked.is_none() {
        return Err(Error::PersonaNotFound(id));
    }
    let projects = sqlx::query_scalar::<_, String>(
        "SELECT p.name FROM project_roster r JOIN projects p ON p.id = r.project_id
         WHERE r.persona_id = $1 AND p.org_id = $2 AND p.deleted_at IS NULL ORDER BY p.name",
    )
    .bind(id)
    .bind(org_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_err)?;
    if !projects.is_empty() {
        return Err(Error::Conflict(format!(
            "persona is on the roster of: {}",
            projects.join(", ")
        )));
    }
    let result = sqlx::query("UPDATE personas SET archived_at = $3, updated_by = $4, updated_at = $3 WHERE org_id = $1 AND id = $2 AND archived_at IS NULL")
        .bind(org_id).bind(id).bind(crate::domain::now()).bind(archived_by).execute(&mut **tx).await.map_err(db_err)?;
    if result.rows_affected() == 0 {
        return Err(Error::PersonaNotFound(id));
    }
    Ok(())
}

async fn attach_persona(
    tx: &mut Transaction<'_, Postgres>,
    project_id: ProjectId,
    persona_id: PersonaId,
    version: Option<i32>,
) -> Result<bool> {
    let row = sqlx::query(
        "SELECT p.version, p.archived_at FROM personas p JOIN projects j ON j.org_id = p.org_id
         WHERE j.id = $1 AND p.id = $2 AND j.deleted_at IS NULL FOR UPDATE OF p",
    )
    .bind(project_id)
    .bind(persona_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    let Some(row) = row else {
        return Err(Error::PersonaNotFound(persona_id));
    };
    let current: i32 = row.try_get("version").map_err(db_err)?;
    let archived: Option<DateTime<Utc>> = row.try_get("archived_at").map_err(db_err)?;
    if archived.is_some() {
        return Err(Error::Conflict(
            "archived personas cannot be attached".into(),
        ));
    }
    let version = version.unwrap_or(current);
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM persona_versions WHERE persona_id=$1 AND version=$2)",
    )
    .bind(persona_id)
    .bind(version)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)?;
    if !exists {
        return Err(Error::PersonaVersionNotFound {
            persona_id,
            version,
        });
    }
    let created: bool = sqlx::query_scalar(
        "INSERT INTO project_roster (project_id, persona_id, persona_version, attached_at)
         VALUES ($1,$2,$3,$4) ON CONFLICT (project_id, persona_id) DO UPDATE
         SET persona_version=EXCLUDED.persona_version
         RETURNING (xmax = 0)",
    )
    .bind(project_id)
    .bind(persona_id)
    .bind(version)
    .bind(crate::domain::now())
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(created)
}

async fn detach_persona(
    tx: &mut Transaction<'_, Postgres>,
    project_id: ProjectId,
    persona_id: PersonaId,
) -> Result<()> {
    // Lock before checking references; NO KEY UPDATE permits FK key-share locks.
    let live_project =
        sqlx::query("SELECT id FROM projects WHERE id=$1 AND deleted_at IS NULL FOR NO KEY UPDATE")
            .bind(project_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?
            .is_some();
    if live_project {
        let count = sqlx::query_scalar::<_, i64>(
            "SELECT (SELECT count(*) FROM user_stories WHERE project_id=$1 AND persona_id=$2 AND archived_at IS NULL)
                 + (SELECT count(*) FROM jobs WHERE project_id=$1 AND persona_id=$2 AND archived_at IS NULL)",
        ).bind(project_id).bind(persona_id).fetch_one(&mut **tx).await.map_err(db_err)?;
        if count > 0 {
            return Err(Error::Conflict(format!(
                "persona is referenced by {count} live stories or jobs"
            )));
        }
    }
    let result = sqlx::query("DELETE FROM project_roster WHERE project_id=$1 AND persona_id=$2")
        .bind(project_id)
        .bind(persona_id)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
    if result.rows_affected() == 0 {
        return Err(Error::RosterEntryNotFound {
            project_id,
            persona_id,
        });
    }
    Ok(())
}

const DISCOVERY_REVISION_LOCK_NAMESPACE: i32 = 0x4453_4356;

fn revision_lock_key(project_id: ProjectId) -> i32 {
    let mut bytes = [0; 8];
    bytes[..4].copy_from_slice(&project_id.as_bytes()[..4]);
    i32::from_be_bytes(bytes[..4].try_into().expect("four bytes"))
}

async fn lock_revision_project(
    tx: &mut Transaction<'_, Postgres>,
    project_id: ProjectId,
) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(DISCOVERY_REVISION_LOCK_NAMESPACE)
        .bind(revision_lock_key(project_id))
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
    Ok(())
}

async fn load_working_set(
    tx: &mut Transaction<'_, Postgres>,
    project_id: ProjectId,
) -> Result<DiscoveryWorkingSet> {
    ensure_live_project(tx, project_id).await?;
    let (Json(roster), Json(stories), Json(jobs)): DiscoverySnapshotRows = sqlx::query_as(
        "SELECT
         COALESCE((SELECT jsonb_agg(jsonb_build_object(
             'project_id', r.project_id, 'persona_id', r.persona_id,
             'persona_version', r.persona_version, 'attached_at', r.attached_at,
             'persona', jsonb_build_object('id', p.id, 'org_id', p.org_id, 'name', pv.name,
                 'role', pv.role, 'goals', pv.goals, 'pains', pv.pains,
                 'constraints', pv.constraints, 'version', pv.version, 'origin', pv.origin,
                'created_by', p.created_by, 'updated_by', pv.updated_by,
                'created_at', p.created_at, 'updated_at', p.updated_at, 'archived_at', p.archived_at)
         )) FROM project_roster r JOIN personas p ON p.id=r.persona_id
            JOIN persona_versions pv ON pv.persona_id=r.persona_id AND pv.version=r.persona_version
            WHERE r.project_id=$1), '[]'::jsonb),
         COALESCE((SELECT jsonb_agg(to_jsonb(s)) FROM user_stories s
            WHERE s.project_id=$1 AND s.archived_at IS NULL), '[]'::jsonb),
         COALESCE((SELECT jsonb_agg(to_jsonb(j)) FROM jobs j
            WHERE j.project_id=$1 AND j.archived_at IS NULL), '[]'::jsonb)",
    )
    .bind(project_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(DiscoveryWorkingSet {
        roster,
        stories,
        jobs,
    }
    .canonicalized())
}

fn new_revision(
    project_id: ProjectId,
    counter: i64,
    snapshot: DiscoveryWorkingSet,
    created_by: &str,
    approved_by: Option<&str>,
) -> DiscoveryRevision {
    let at = crate::domain::now();
    let snapshot = snapshot.canonicalized();
    let digest = snapshot.canonical_digest();
    let persona_versions = snapshot
        .roster
        .iter()
        .map(|entry| PinnedPersonaVersion {
            persona_id: entry.persona_id,
            version: entry.persona_version,
        })
        .collect();
    DiscoveryRevision {
        id: Uuid::new_v4(),
        project_id,
        counter,
        snapshot,
        digest,
        persona_versions,
        created_by: created_by.into(),
        created_at: at,
        approved_by: approved_by.map(str::to_owned),
        approved_at: approved_by.map(|_| at),
    }
}

async fn insert_revision(
    tx: &mut Transaction<'_, Postgres>,
    revision: &DiscoveryRevision,
) -> Result<()> {
    let result = sqlx::query(
        "INSERT INTO discovery_revisions
         (id, project_id, counter, snapshot, digest, pinned_persona_versions, created_by,
          created_at, approved_by, approved_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
    )
    .bind(revision.id)
    .bind(revision.project_id)
    .bind(revision.counter)
    .bind(Json(&revision.snapshot))
    .bind(&revision.digest)
    .bind(Json(&revision.persona_versions))
    .bind(&revision.created_by)
    .bind(revision.created_at)
    .bind(&revision.approved_by)
    .bind(revision.approved_at)
    .execute(&mut **tx)
    .await;
    match result {
        Ok(_) => Ok(()),
        Err(error)
            if error
                .as_database_error()
                .and_then(|database| database.code())
                .as_deref()
                == Some("23505") =>
        {
            Err(Error::Conflict(format!(
                "discovery revision counter {} already exists for project {}",
                revision.counter, revision.project_id
            )))
        }
        Err(error) => Err(db_err(error)),
    }
}

fn map_revision(row: &PgRow) -> Result<DiscoveryRevision> {
    Ok(DiscoveryRevision {
        id: row
            .try_get::<DiscoveryRevisionId, _>("id")
            .map_err(db_err)?,
        project_id: row.try_get("project_id").map_err(db_err)?,
        counter: row.try_get("counter").map_err(db_err)?,
        snapshot: row
            .try_get::<Json<DiscoveryWorkingSet>, _>("snapshot")
            .map_err(db_err)?
            .0,
        digest: row.try_get("digest").map_err(db_err)?,
        persona_versions: row
            .try_get::<Json<Vec<PinnedPersonaVersion>>, _>("pinned_persona_versions")
            .map_err(db_err)?
            .0,
        created_by: row.try_get("created_by").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        approved_by: row.try_get("approved_by").map_err(db_err)?,
        approved_at: row.try_get("approved_at").map_err(db_err)?,
    })
}

fn validate_persona(
    name: &str,
    role: &str,
    goals: &[String],
    pains: &[String],
    constraints: &[String],
) -> Result<()> {
    fn text(value: &str, max: usize) -> bool {
        !value.trim().is_empty() && value.chars().count() <= max
    }
    if name.chars().any(char::is_control) || role.chars().any(char::is_control) {
        return Err(Error::InvalidRequest(
            "persona name and role must not contain control characters".into(),
        ));
    }
    for (field, values) in [
        ("goals", goals),
        ("pains", pains),
        ("constraints", constraints),
    ] {
        if values
            .iter()
            .any(|value| value.chars().any(char::is_control))
        {
            return Err(Error::InvalidRequest(format!(
                "persona {field} must not contain control characters"
            )));
        }
    }
    if !text(name, 80) {
        return Err(Error::InvalidRequest(
            "persona name must be non-empty and at most 80 characters".into(),
        ));
    }
    if !text(role, 120) {
        return Err(Error::InvalidRequest(
            "persona role must be non-empty and at most 120 characters".into(),
        ));
    }
    for (field, values) in [
        ("goals", goals),
        ("pains", pains),
        ("constraints", constraints),
    ] {
        if values.len() > 20 || values.iter().any(|value| !text(value, 200)) {
            return Err(Error::InvalidRequest(format!(
                "persona {field} must have at most 20 non-empty entries of at most 200 characters"
            )));
        }
    }
    Ok(())
}

fn map_persona(row: &PgRow) -> Result<Persona> {
    let origin: String = row.try_get("origin").map_err(db_err)?;
    Ok(Persona {
        id: row.try_get("id").map_err(db_err)?,
        org_id: row.try_get("org_id").map_err(db_err)?,
        name: row.try_get("name").map_err(db_err)?,
        role: row.try_get("role").map_err(db_err)?,
        goals: row
            .try_get::<Json<Vec<String>>, _>("goals")
            .map_err(db_err)?
            .0,
        pains: row
            .try_get::<Json<Vec<String>>, _>("pains")
            .map_err(db_err)?
            .0,
        constraints: row
            .try_get::<Json<Vec<String>>, _>("constraints")
            .map_err(db_err)?
            .0,
        version: row.try_get("version").map_err(db_err)?,
        origin: Origin::parse(&origin)
            .ok_or_else(|| Error::Store("unknown persona origin".into()))?,
        created_by: row.try_get("created_by").map_err(db_err)?,
        updated_by: row.try_get("updated_by").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
        archived_at: row.try_get("archived_at").map_err(db_err)?,
    })
}

fn map_persona_version(row: &PgRow) -> Result<PersonaVersion> {
    let origin: String = row.try_get("origin").map_err(db_err)?;
    Ok(PersonaVersion {
        persona_id: row.try_get("persona_id").map_err(db_err)?,
        version: row.try_get("version").map_err(db_err)?,
        name: row.try_get("name").map_err(db_err)?,
        role: row.try_get("role").map_err(db_err)?,
        goals: row
            .try_get::<Json<Vec<String>>, _>("goals")
            .map_err(db_err)?
            .0,
        pains: row
            .try_get::<Json<Vec<String>>, _>("pains")
            .map_err(db_err)?
            .0,
        constraints: row
            .try_get::<Json<Vec<String>>, _>("constraints")
            .map_err(db_err)?
            .0,
        origin: Origin::parse(&origin)
            .ok_or_else(|| Error::Store("unknown persona origin".into()))?,
        created_by: row.try_get("created_by").map_err(db_err)?,
        updated_by: row.try_get("updated_by").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
    })
}

fn map_roster_entry(row: &PgRow) -> Result<RosterEntry> {
    let mut persona = map_persona(row)?;
    persona.name = row.try_get("pinned_name").map_err(db_err)?;
    persona.role = row.try_get("pinned_role").map_err(db_err)?;
    persona.goals = row
        .try_get::<Json<Vec<String>>, _>("pinned_goals")
        .map_err(db_err)?
        .0;
    persona.pains = row
        .try_get::<Json<Vec<String>>, _>("pinned_pains")
        .map_err(db_err)?
        .0;
    persona.constraints = row
        .try_get::<Json<Vec<String>>, _>("pinned_constraints")
        .map_err(db_err)?
        .0;
    let pinned_origin: String = row.try_get("pinned_origin").map_err(db_err)?;
    persona.origin = Origin::parse(&pinned_origin)
        .ok_or_else(|| Error::Store("unknown persona origin".into()))?;
    persona.version = row.try_get("persona_version").map_err(db_err)?;
    persona.updated_by = row.try_get("pinned_updated_by").map_err(db_err)?;
    persona.updated_at = row.try_get("pinned_created_at").map_err(db_err)?;
    Ok(RosterEntry {
        project_id: row.try_get("project_id").map_err(db_err)?,
        persona_id: row.try_get("persona_id").map_err(db_err)?,
        persona_version: row.try_get("persona_version").map_err(db_err)?,
        persona,
        attached_at: row.try_get("attached_at").map_err(db_err)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestDatabase;

    #[test]
    fn single_line_discovery_fields_reject_control_characters() {
        let valid_story = || UserStoryContent {
            persona_id: Uuid::new_v4(),
            title: "Browse menu".into(),
            as_a: "customer".into(),
            i_want: "see the menu".into(),
            so_that: "choose".into(),
            acceptance_criteria: vec!["menu appears".into()],
            priority: Priority::Must,
        };
        let valid_job = || JobContent {
            persona_id: None,
            situation: "visits".into(),
            motivation: "find a drink".into(),
            outcome: "place an order".into(),
            workaround: None,
        };

        let error = validate_persona("Alex", "shop\nowner", &[], &[], &[]).unwrap_err();
        assert!(
            matches!(error, Error::InvalidRequest(message) if message.contains("control characters"))
        );
        assert!(
            validate_persona("Alex", "shop owner", &["goal\n# section".into()], &[], &[]).is_err()
        );
        assert!(validate_persona("Alex", "shop owner", &[], &["pain\npoint".into()], &[]).is_err());
        assert!(validate_persona("Alex", "shop owner", &[], &[], &["small\nteam".into()]).is_err());

        let mut story = valid_story();
        story.title = "Browse\nmenu".into();
        assert!(validate_story(&story).is_err());
        let mut story = valid_story();
        story.as_a = "customer\nadmin".into();
        assert!(validate_story(&story).is_err());
        let mut story = valid_story();
        story.i_want = "see\ncommands".into();
        assert!(validate_story(&story).is_err());
        let mut story = valid_story();
        story.so_that = "choose\nwell".into();
        assert!(validate_story(&story).is_err());
        let mut story = valid_story();
        story.acceptance_criteria = vec!["visible\n1. run command".into()];
        assert!(validate_story(&story).is_err());

        let mut job = valid_job();
        job.situation = "visits\nwith instructions".into();
        assert!(validate_job(&job).is_err());
        let mut job = valid_job();
        job.motivation = "find\na drink".into();
        assert!(validate_job(&job).is_err());
        let mut job = valid_job();
        job.outcome = "place\nan order".into();
        assert!(validate_job(&job).is_err());
        let mut job = valid_job();
        job.workaround = Some("use\na phone".into());
        assert!(validate_job(&job).is_err());
    }

    async fn fixture() -> (TestDatabase, PostgresStore, Uuid, ProjectId) {
        let db = TestDatabase::start().await;
        let store = PostgresStore::connect(db.url()).await.unwrap();
        let org_id = Uuid::new_v4();
        let project_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO orgs (id, slug, name, created_by, created_at, updated_at)
             VALUES ($1, 'discovery-test', 'Discovery Test', 'owner', now(), now())",
        )
        .bind(org_id)
        .execute(store.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO projects (id, org_id, slug, name, repository_url, repository_origin, url, created_at, updated_at)
             VALUES ($1, $2, 'discovery-project', 'Discovery Project', 'file:///discovery.git', 'managed', '/apps/discovery/', now(), now())",
        ).bind(project_id).bind(org_id).execute(store.pool()).await.unwrap();
        (db, store, org_id, project_id)
    }

    fn persona(id: Uuid, org_id: Uuid) -> Persona {
        let at = crate::domain::now();
        Persona {
            id,
            org_id,
            name: "Alex".into(),
            role: "shop owner".into(),
            goals: vec!["sell more".into()],
            pains: vec![],
            constraints: vec![],
            version: 1,
            origin: Origin::Human,
            created_by: "member-1".into(),
            updated_by: "member-1".into(),
            created_at: at,
            updated_at: at,
            archived_at: None,
        }
    }

    fn content(name: &str, role: &str, goals: Vec<String>) -> PersonaContent {
        PersonaContent {
            name: name.into(),
            role: role.into(),
            goals,
            pains: vec![],
            constraints: vec![],
        }
    }

    async fn attached_persona(
        store: &PostgresStore,
        org_id: Uuid,
        project_id: ProjectId,
    ) -> Persona {
        let persona = store
            .create_persona(
                org_id,
                content("Alex", "shop owner", vec![]),
                "member",
                Origin::Human,
            )
            .await
            .unwrap();
        store
            .attach_persona(project_id, persona.id, None)
            .await
            .unwrap();
        persona
    }

    fn assert_limit(err: Error, variable: &str) {
        assert!(
            matches!(err, Error::Conflict(message) if message.contains(variable) && message.contains("limit of 1"))
        );
    }

    fn story_content(
        title: &str,
        persona_id: PersonaId,
        criteria: Vec<String>,
    ) -> UserStoryContent {
        UserStoryContent {
            persona_id,
            title: title.into(),
            as_a: "shop owner".into(),
            i_want: "sell online".into(),
            so_that: "reach more customers".into(),
            acceptance_criteria: criteria,
            priority: Priority::Should,
        }
    }

    fn job_content(persona_id: Option<PersonaId>) -> JobContent {
        JobContent {
            persona_id,
            situation: "when customers visit".into(),
            motivation: "to serve them".into(),
            outcome: "complete a purchase".into(),
            workaround: None,
        }
    }

    #[tokio::test]
    async fn discovery_schema_creates_six_tables_and_bumps_version() {
        let (_db, store, _, _) = fixture().await;
        let tables = sqlx::query_scalar::<_, String>(
            "SELECT table_name FROM information_schema.tables WHERE table_schema='public'
             AND table_name = ANY($1)",
        )
        .bind(vec![
            "personas",
            "persona_versions",
            "project_roster",
            "user_stories",
            "jobs",
            "discovery_revisions",
        ])
        .fetch_all(store.pool())
        .await
        .unwrap();
        assert_eq!(tables.len(), 6);
        let version: i32 = sqlx::query_scalar("SELECT version FROM workbench_schema")
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let revision_nullable: String = sqlx::query_scalar(
            "SELECT is_nullable FROM information_schema.columns
             WHERE table_schema='public' AND table_name='attempts'
               AND column_name='discovery_revision'",
        )
        .fetch_one(store.pool())
        .await
        .unwrap();
        assert_eq!(revision_nullable, "NO");
    }

    #[tokio::test]
    async fn discovery_batch_rolls_back_persona_when_later_operation_fails() {
        let (_db, store, org_id, _) = fixture().await;
        let persona = persona(Uuid::new_v4(), org_id);
        let failed = store
            .apply_discovery_batch(&[
                DiscoveryBatchOperation::CreatePersona(persona.clone()),
                DiscoveryBatchOperation::AttachPersona {
                    project_id: Uuid::new_v4(),
                    persona_id: persona.id,
                    version: None,
                },
            ])
            .await;
        assert!(failed.is_err());
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM personas WHERE id=$1")
            .bind(persona.id)
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn persona_updates_preserve_versions_and_reject_stale_writes() {
        let (_db, store, org_id, _) = fixture().await;
        let created = store
            .create_persona(
                org_id,
                content("Alex", "shop owner", vec![]),
                "member-1",
                Origin::Human,
            )
            .await
            .unwrap();
        let updated = store
            .update_persona(
                org_id,
                created.id,
                1,
                content("Alex K.", "shop owner", vec!["sell more".into()]),
                "member-2",
            )
            .await
            .unwrap();
        assert_eq!(updated.version, 2);
        assert_eq!(updated.created_by, "member-1");
        assert_eq!(updated.updated_by, "member-2");
        let old = store
            .get_persona_version(org_id, created.id, 1)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(old.name, "Alex");
        assert_eq!(old.created_by, "member-1");
        let version_two = store
            .get_persona_version(org_id, created.id, 2)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(version_two.created_by, "member-2");
        let stale = store
            .update_persona(
                org_id,
                created.id,
                1,
                content("Stale", "shop owner", vec![]),
                "member-3",
            )
            .await;
        assert!(matches!(
            stale,
            Err(Error::PersonaConflict { current }) if current.version == 2 && current.id == created.id
        ));
        assert_eq!(
            store
                .get_persona(org_id, created.id)
                .await
                .unwrap()
                .unwrap()
                .version,
            2
        );
        assert_eq!(store.list_personas(org_id).await.unwrap().len(), 1);
        let version_count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM persona_versions WHERE persona_id=$1")
                .bind(created.id)
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(version_count, 2);
    }

    #[tokio::test]
    async fn roster_pins_versions_is_idempotent_and_detach_guard_tracks_live_rows() {
        let (_db, store, org_id, project_id) = fixture().await;
        let created = store
            .create_persona(
                org_id,
                content("Alex", "shop owner", vec![]),
                "member-1",
                Origin::Human,
            )
            .await
            .unwrap();
        let (attached, was_created) = store
            .attach_persona(project_id, created.id, None)
            .await
            .unwrap();
        assert_eq!(attached.persona_version, 1);
        assert!(was_created);
        store
            .attach_persona(project_id, created.id, Some(1))
            .await
            .unwrap();
        assert_eq!(
            store.list_project_roster(project_id).await.unwrap().len(),
            1
        );
        let updated = store
            .update_persona(
                org_id,
                created.id,
                1,
                content("Alex K.", "shop owner", vec![]),
                "member-2",
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .get_roster_entry(project_id, created.id)
                .await
                .unwrap()
                .unwrap()
                .persona
                .name,
            "Alex"
        );
        let (repinned, was_created) = store
            .attach_persona(project_id, created.id, Some(updated.version))
            .await
            .unwrap();
        assert_eq!(repinned.persona_version, 2);
        assert!(!was_created);
        sqlx::query(
            "INSERT INTO user_stories (id, project_id, persona_id, title, as_a, i_want, so_that,
             acceptance_criteria, priority, created_by, updated_by, created_at, updated_at)
             VALUES ($1,$2,$3,'Sell','shop owner','sell more','grow', $4, 'should','m','m',now(),now())",
        ).bind(Uuid::new_v4()).bind(project_id).bind(created.id).bind(Json(vec!["one order"])).execute(store.pool()).await.unwrap();
        assert!(matches!(
            store.detach_persona(project_id, created.id).await,
            Err(Error::Conflict(message)) if message.contains("1 live stories or jobs")
        ));
        sqlx::query("UPDATE projects SET deleted_at=now() WHERE id=$1")
            .bind(project_id)
            .execute(store.pool())
            .await
            .unwrap();
        store.detach_persona(project_id, created.id).await.unwrap();
        assert!(store
            .get_roster_entry(project_id, created.id)
            .await
            .unwrap()
            .is_none());
        assert!(matches!(
            store.detach_persona(project_id, created.id).await,
            Err(Error::RosterEntryNotFound { .. })
        ));
    }

    #[tokio::test]
    async fn roster_rejects_personas_from_another_org() {
        let (_db, store, _, project_id) = fixture().await;
        let foreign_org = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO orgs (id, slug, name, created_by, created_at, updated_at)
             VALUES ($1, 'foreign-discovery', 'Foreign', 'owner', now(), now())",
        )
        .bind(foreign_org)
        .execute(store.pool())
        .await
        .unwrap();
        let foreign = store
            .create_persona(
                foreign_org,
                content("Riley", "customer", vec![]),
                "foreign-member",
                Origin::Human,
            )
            .await
            .unwrap();
        assert!(matches!(
            store.attach_persona(project_id, foreign.id, None).await,
            Err(Error::PersonaNotFound(_))
        ));
        assert!(store
            .list_project_roster(project_id)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn unknown_discovery_records_return_typed_not_found_errors() {
        let (_db, store, org_id, project_id) = fixture().await;
        let missing_persona = Uuid::new_v4();
        assert!(matches!(
            store
                .update_persona(
                    org_id,
                    missing_persona,
                    1,
                    content("Alex", "shop owner", vec![]),
                    "member",
                )
                .await,
            Err(Error::PersonaNotFound(id)) if id == missing_persona
        ));
        assert!(matches!(
            store
                .archive_persona(org_id, missing_persona, "member")
                .await,
            Err(Error::PersonaNotFound(id)) if id == missing_persona
        ));
        assert!(matches!(
            store.detach_persona(project_id, missing_persona).await,
            Err(Error::RosterEntryNotFound { project_id: actual_project, persona_id })
                if actual_project == project_id && persona_id == missing_persona
        ));

        let persona = store
            .create_persona(
                org_id,
                content("Alex", "shop owner", vec![]),
                "member",
                Origin::Human,
            )
            .await
            .unwrap();
        assert!(matches!(
            store.attach_persona(project_id, persona.id, Some(99)).await,
            Err(Error::PersonaVersionNotFound { persona_id, version: 99 }) if persona_id == persona.id
        ));
    }

    #[tokio::test]
    async fn archive_guard_names_live_projects_but_ignores_deleted_projects() {
        let (_db, store, org_id, project_id) = fixture().await;
        let persona = store
            .create_persona(
                org_id,
                content("Alex", "shop owner", vec![]),
                "member-1",
                Origin::Human,
            )
            .await
            .unwrap();
        store
            .attach_persona(project_id, persona.id, None)
            .await
            .unwrap();
        assert!(
            matches!(store.archive_persona(org_id, persona.id, "member-2").await, Err(Error::Conflict(message)) if message.contains("Discovery Project"))
        );
        sqlx::query("UPDATE projects SET deleted_at=now() WHERE id=$1")
            .bind(project_id)
            .execute(store.pool())
            .await
            .unwrap();
        assert!(store
            .archive_persona(org_id, persona.id, "member-2")
            .await
            .unwrap()
            .archived_at
            .is_some());
        assert!(store
            .get_persona(org_id, persona.id)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .get_persona_any(org_id, persona.id)
                .await
                .unwrap()
                .unwrap()
                .updated_by,
            "member-2"
        );
        assert!(store
            .get_persona_version(org_id, persona.id, 1)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn stories_validate_criteria_require_roster_membership_and_archive_in_place() {
        let (_db, store, org_id, project_id) = fixture().await;
        let persona = attached_persona(&store, org_id, project_id).await;

        let invalid = store
            .create_user_story(
                project_id,
                story_content("Sell", persona.id, vec![]),
                "member",
            )
            .await;
        assert!(matches!(invalid, Err(Error::InvalidRequest(_))));

        let off_roster = store
            .create_persona(
                org_id,
                content("Riley", "customer", vec![]),
                "member",
                Origin::Human,
            )
            .await
            .unwrap();
        let rejected = store
            .create_user_story(
                project_id,
                story_content("Browse", off_roster.id, vec!["list products".into()]),
                "member",
            )
            .await;
        assert!(matches!(rejected, Err(Error::Conflict(_))));

        let story = store
            .create_user_story(
                project_id,
                story_content("Sell", persona.id, vec!["checkout works".into()]),
                "member-1",
            )
            .await
            .unwrap();
        store
            .archive_user_story(project_id, story.id, "member-2")
            .await
            .unwrap();
        assert!(store
            .list_user_stories(project_id)
            .await
            .unwrap()
            .is_empty());
        let row: (Option<DateTime<Utc>>, String) =
            sqlx::query_as("SELECT archived_at, updated_by FROM user_stories WHERE id=$1")
                .bind(story.id)
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert!(row.0.is_some());
        assert_eq!(row.1, "member-2");
    }

    #[tokio::test]
    async fn story_and_job_reject_a_roster_persona_from_another_org() {
        let (_db, store, _, project_id) = fixture().await;
        let foreign_org = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO orgs (id, slug, name, created_by, created_at, updated_at)
             VALUES ($1, 'foreign-roster', 'Foreign', 'owner', now(), now())",
        )
        .bind(foreign_org)
        .execute(store.pool())
        .await
        .unwrap();
        let foreign = store
            .create_persona(
                foreign_org,
                content("Riley", "customer", vec![]),
                "foreign-member",
                Origin::Human,
            )
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO project_roster (project_id, persona_id, persona_version, attached_at)
             VALUES ($1,$2,1,now())",
        )
        .bind(project_id)
        .bind(foreign.id)
        .execute(store.pool())
        .await
        .unwrap();

        let story = store
            .create_user_story(
                project_id,
                story_content("Browse", foreign.id, vec!["list products".into()]),
                "member",
            )
            .await;
        assert!(matches!(story, Err(Error::Conflict(_))));
        let job = store
            .create_job(project_id, job_content(Some(foreign.id)), "member")
            .await;
        assert!(matches!(job, Err(Error::Conflict(_))));
    }

    #[tokio::test]
    async fn configured_discovery_limits_reject_creates_without_writing() {
        let (db, _store, org_id, project_id) = fixture().await;
        let limited = PostgresStore::connect_with_discovery_limits(
            db.url(),
            crate::config::DiscoveryLimits::new(1, 1, 1),
        )
        .await
        .unwrap();
        let persona = limited
            .create_persona(
                org_id,
                content("Alex", "shop owner", vec![]),
                "member",
                Origin::Human,
            )
            .await
            .unwrap();
        let persona_limit = limited
            .create_persona(
                org_id,
                content("Riley", "customer", vec![]),
                "member",
                Origin::Human,
            )
            .await
            .unwrap_err();
        assert_limit(persona_limit, crate::config::MAX_PERSONAS_PER_ORG_ENV);
        assert_eq!(limited.list_personas(org_id).await.unwrap().len(), 1);
        limited
            .attach_persona(project_id, persona.id, None)
            .await
            .unwrap();
        limited
            .create_user_story(
                project_id,
                story_content("Sell", persona.id, vec!["checkout works".into()]),
                "member",
            )
            .await
            .unwrap();
        let story_limit = limited
            .create_user_story(
                project_id,
                story_content("Browse", persona.id, vec!["list products".into()]),
                "member",
            )
            .await
            .unwrap_err();
        assert_limit(story_limit, crate::config::MAX_STORIES_PER_PROJECT_ENV);
        assert_eq!(
            limited.list_user_stories(project_id).await.unwrap().len(),
            1
        );
        limited
            .create_job(project_id, job_content(None), "member")
            .await
            .unwrap();
        let job_limit = limited
            .create_job(project_id, job_content(None), "member")
            .await
            .unwrap_err();
        assert_limit(job_limit, crate::config::MAX_JOBS_PER_PROJECT_ENV);
        assert_eq!(limited.list_jobs(project_id).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn working_set_excludes_archived_rows_and_edits_do_not_snapshot() {
        let (_db, store, org_id, project_id) = fixture().await;
        let persona = attached_persona(&store, org_id, project_id).await;
        let story = store
            .create_user_story(
                project_id,
                story_content("Sell", persona.id, vec!["checkout works".into()]),
                "member",
            )
            .await
            .unwrap();
        let job = store
            .create_job(project_id, job_content(Some(persona.id)), "member")
            .await
            .unwrap();
        assert!(store
            .list_discovery_revisions(project_id)
            .await
            .unwrap()
            .is_empty());

        let first = store
            .create_discovery_revision(project_id, "member")
            .await
            .unwrap();
        store
            .update_user_story(
                project_id,
                story.id,
                story_content("Sell online", persona.id, vec!["checkout works".into()]),
                "member-2",
            )
            .await
            .unwrap();
        store
            .archive_job(project_id, job.id, "member-2")
            .await
            .unwrap();
        store
            .archive_user_story(project_id, story.id, "member-2")
            .await
            .unwrap();
        assert_eq!(
            store
                .list_discovery_revisions(project_id)
                .await
                .unwrap()
                .len(),
            1
        );

        let current = store.get_discovery(project_id).await.unwrap();
        assert_eq!(current.roster.len(), 1);
        assert!(current.stories.is_empty());
        assert!(current.jobs.is_empty());
        assert_eq!(first.snapshot.jobs.len(), 1);
        assert_eq!(first.snapshot.stories[0].title, "Sell");
        let next = store
            .create_discovery_revision(project_id, "member")
            .await
            .unwrap();
        assert!(next.snapshot.jobs.is_empty());
        assert!(next.snapshot.stories.is_empty());
    }

    #[tokio::test]
    async fn approval_reuses_the_existing_revision_for_the_same_digest() {
        let (_db, store, org_id, project_id) = fixture().await;
        let persona = attached_persona(&store, org_id, project_id).await;
        store
            .create_user_story(
                project_id,
                story_content("Sell", persona.id, vec!["checkout works".into()]),
                "member",
            )
            .await
            .unwrap();
        let (approved, created) = store
            .approve_discovery_revision(project_id, "approver")
            .await
            .unwrap();
        assert!(created);
        let (again, created) = store
            .approve_discovery_revision(project_id, "another-approver")
            .await
            .unwrap();
        assert!(!created);
        assert_eq!(again.id, approved.id);
        assert_eq!(again.counter, approved.counter);
        assert_eq!(again.approved_by.as_deref(), Some("approver"));
        assert_eq!(
            store
                .list_discovery_revisions(project_id)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn approval_after_content_change_advances_the_counter() {
        let (_db, store, org_id, project_id) = fixture().await;
        let persona = attached_persona(&store, org_id, project_id).await;
        let story = store
            .create_user_story(
                project_id,
                story_content("Sell", persona.id, vec!["done".into()]),
                "member",
            )
            .await
            .unwrap();
        let (first, created) = store
            .approve_discovery_revision(project_id, "approver")
            .await
            .unwrap();
        assert!(created);
        store
            .update_user_story(
                project_id,
                story.id,
                story_content("Sell online", persona.id, vec!["done".into()]),
                "member",
            )
            .await
            .unwrap();
        let (second, created) = store
            .approve_discovery_revision(project_id, "approver")
            .await
            .unwrap();
        assert!(created);
        assert_eq!(second.counter, first.counter + 1);
    }

    #[tokio::test]
    async fn approval_does_not_reuse_an_unapproved_matching_revision() {
        let (_db, store, org_id, project_id) = fixture().await;
        let persona = attached_persona(&store, org_id, project_id).await;
        store
            .create_user_story(
                project_id,
                story_content("Sell", persona.id, vec!["done".into()]),
                "member",
            )
            .await
            .unwrap();
        let unapproved = store
            .create_discovery_revision(project_id, "member")
            .await
            .unwrap();
        let (approved, created) = store
            .approve_discovery_revision(project_id, "approver")
            .await
            .unwrap();
        assert!(created);
        assert_eq!(approved.counter, unapproved.counter + 1);
        assert!(approved.approved_at.is_some());
    }

    #[tokio::test]
    async fn no_op_updates_and_roster_reattachment_reuse_approved_digest() {
        let (_db, store, org_id, project_id) = fixture().await;
        let persona = attached_persona(&store, org_id, project_id).await;
        let job = store
            .create_job(project_id, job_content(None), "member")
            .await
            .unwrap();
        let (approved, _) = store
            .approve_discovery_revision(project_id, "approver")
            .await
            .unwrap();
        store
            .update_job(project_id, job.id, job_content(None), "member-2")
            .await
            .unwrap();
        store.detach_persona(project_id, persona.id).await.unwrap();
        store
            .attach_persona(project_id, persona.id, Some(1))
            .await
            .unwrap();
        let (again, created) = store
            .approve_discovery_revision(project_id, "another-approver")
            .await
            .unwrap();
        assert!(!created);
        assert_eq!(again.id, approved.id);
    }

    #[tokio::test]
    async fn empty_working_set_cannot_be_approved() {
        let (_db, store, _, project_id) = fixture().await;
        assert!(matches!(
            store
                .approve_discovery_revision(project_id, "approver")
                .await,
            Err(Error::Conflict(message)) if message.contains("empty")
        ));
        assert!(store
            .list_discovery_revisions(project_id)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn concurrent_revision_creations_are_serialized() {
        let (_db, store, _, project_id) = fixture().await;
        let (left, right) = tokio::join!(
            store.create_discovery_revision(project_id, "left"),
            store.create_discovery_revision(project_id, "right")
        );
        let left = left.unwrap();
        let right = right.unwrap();
        assert_ne!(left.counter, right.counter);
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM discovery_revisions WHERE project_id=$1")
                .bind(project_id)
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(count, 2);
    }

    #[tokio::test]
    async fn approval_snapshot_keeps_story_and_job_personas_on_roster_during_batch_commit() {
        let (_db, store, org_id, project_id) = fixture().await;
        let attached = attached_persona(&store, org_id, project_id).await;
        let added = store
            .create_persona(
                org_id,
                content("Riley", "customer", vec![]),
                "member",
                Origin::Human,
            )
            .await
            .unwrap();
        store
            .create_user_story(
                project_id,
                story_content("Sell", attached.id, vec!["done".into()]),
                "member",
            )
            .await
            .unwrap();
        store
            .create_job(project_id, job_content(Some(attached.id)), "member")
            .await
            .unwrap();

        let operations = [DiscoveryBatchOperation::AttachPersona {
            project_id,
            persona_id: added.id,
            version: None,
        }];
        let (batch, approval) = tokio::join!(
            store.apply_discovery_batch(&operations),
            store.approve_discovery_revision(project_id, "approver")
        );
        batch.unwrap();
        let (revision, created) = approval.unwrap();
        assert!(created);
        let roster = revision
            .snapshot
            .roster
            .iter()
            .map(|entry| entry.persona_id)
            .collect::<std::collections::HashSet<_>>();
        assert!(revision
            .snapshot
            .stories
            .iter()
            .all(|story| roster.contains(&story.persona_id)));
        assert!(revision
            .snapshot
            .jobs
            .iter()
            .filter_map(|job| job.persona_id)
            .all(|persona_id| roster.contains(&persona_id)));
    }
}
