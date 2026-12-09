use super::*;
use crate::domain::{PersonaContent, PersonaId, ProjectId};
use sqlx::types::Json;

/// One mutation in an atomic discovery batch.
#[derive(Debug, Clone)]
pub enum DiscoveryBatchOperation {
    CreatePersona(Persona),
    UpdatePersona {
        org_id: Uuid,
        persona_id: PersonaId,
        base_version: i32,
        content: PersonaContent,
        updated_by: String,
    },
    ArchivePersona {
        org_id: Uuid,
        persona_id: PersonaId,
        archived_by: String,
    },
    AttachPersona {
        project_id: ProjectId,
        persona_id: PersonaId,
        version: Option<i32>,
    },
    DetachPersona {
        project_id: ProjectId,
        persona_id: PersonaId,
    },
}

impl PostgresStore {
    /// Applies discovery mutations atomically; any invalid operation rolls back the batch.
    pub async fn apply_discovery_batch(
        &self,
        operations: &[DiscoveryBatchOperation],
    ) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        for operation in operations {
            match operation {
                DiscoveryBatchOperation::CreatePersona(persona) => {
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
                    insert_persona(&mut tx, persona).await?;
                }
                DiscoveryBatchOperation::UpdatePersona {
                    org_id,
                    persona_id,
                    base_version,
                    content,
                    updated_by,
                } => {
                    update_persona(
                        &mut tx,
                        *org_id,
                        *persona_id,
                        *base_version,
                        content,
                        updated_by,
                    )
                    .await?;
                }
                DiscoveryBatchOperation::ArchivePersona {
                    org_id,
                    persona_id,
                    archived_by,
                } => {
                    archive_persona(&mut tx, *org_id, *persona_id, archived_by).await?;
                }
                DiscoveryBatchOperation::AttachPersona {
                    project_id,
                    persona_id,
                    version,
                } => {
                    attach_persona(&mut tx, *project_id, *persona_id, *version).await?;
                }
                DiscoveryBatchOperation::DetachPersona {
                    project_id,
                    persona_id,
                } => {
                    detach_persona(&mut tx, *project_id, *persona_id).await?;
                }
            }
        }
        tx.commit().await.map_err(db_err)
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
            .await?;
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
    ) -> Result<bool> {
        self.apply_discovery_batch(&[DiscoveryBatchOperation::ArchivePersona {
            org_id,
            persona_id: id,
            archived_by: archived_by.into(),
        }])
        .await?;
        Ok(self
            .get_persona_any(org_id, id)
            .await?
            .is_some_and(|p| p.archived_at.is_some()))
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
    ) -> Result<RosterEntry> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        attach_persona(&mut tx, project_id, persona_id, version).await?;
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
        Ok(entry)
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
        .await?;
        Ok(())
    }
}

async fn insert_persona(tx: &mut Transaction<'_, Postgres>, persona: &Persona) -> Result<()> {
    sqlx::query(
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
    .await
    .map_err(db_err)?;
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
) -> Result<()> {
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
    sqlx::query(
        "INSERT INTO project_roster (project_id, persona_id, persona_version, attached_at)
         VALUES ($1,$2,$3,$4) ON CONFLICT (project_id, persona_id) DO UPDATE
         SET persona_version=EXCLUDED.persona_version",
    )
    .bind(project_id)
    .bind(persona_id)
    .bind(version)
    .bind(crate::domain::now())
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn detach_persona(
    tx: &mut Transaction<'_, Postgres>,
    project_id: ProjectId,
    persona_id: PersonaId,
) -> Result<()> {
    let live_project =
        sqlx::query("SELECT id FROM projects WHERE id=$1 AND deleted_at IS NULL FOR UPDATE")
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
        let attached = store
            .attach_persona(project_id, created.id, None)
            .await
            .unwrap();
        assert_eq!(attached.persona_version, 1);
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
        let repinned = store
            .attach_persona(project_id, created.id, Some(updated.version))
            .await
            .unwrap();
        assert_eq!(repinned.persona_version, 2);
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
            .unwrap());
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
}
