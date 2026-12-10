use super::{db_err, PostgresStore};
use crate::{Error, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::types::Json;
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

pub const MAX_BULK_DECISIONS: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionDraft {
    pub id: Uuid,
    pub project_id: Uuid,
    pub board_stage_id: Uuid,
    pub question: String,
    pub kind: String,
    pub evidence: Value,
    pub attempt_id: Uuid,
    pub options: Vec<Value>,
    pub default_applied: Option<String>,
    pub blocking: String,
    pub audience: String,
    pub dedupe_key: String,
    pub previous_decision_id: Option<Uuid>,
    pub affected_work_item_ids: Vec<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredDecision {
    pub id: Uuid,
    pub project_id: Uuid,
    pub question: String,
    pub kind: String,
    pub answer_state: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionAnswerEvent {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub decision_id: Uuid,
    pub subject: String,
    pub answer: String,
    pub resulting_work_item_ids: Vec<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionHistory {
    pub decision: StoredDecision,
    pub events: Vec<DecisionAnswerEvent>,
}

struct NewAnswerEvent<'a> {
    org_id: Uuid,
    project_id: Uuid,
    decision_id: Uuid,
    subject: &'a str,
    answer: &'a str,
    resulting_work_item_ids: &'a [Uuid],
    at: DateTime<Utc>,
}

impl PostgresStore {
    pub async fn file_decision(&self, draft: &DecisionDraft) -> Result<StoredDecision> {
        validate_draft(draft)?;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        lock_project(&mut tx, draft.project_id).await?;
        let row = sqlx::query(
            "INSERT INTO work_items
             (id, project_id, board_stage_id, title, kind, position, decision_kind,
              question, options, default_applied, blocking, audience, answer_state,
              dedupe_key, previous_decision_id, created_at, updated_at)
             SELECT $1, p.id, s.id, $4, 'decision',
                    COALESCE((SELECT MAX(position) + 1 FROM work_items WHERE board_stage_id=s.id), 0),
                    $5, $4, $6, $7, $8, $9, 'open', $10, $11, $12, $12
             FROM projects p JOIN board_stages s ON s.project_id=p.id AND s.id=$3
             WHERE p.id=$2 AND p.deleted_at IS NULL AND s.auto_start=false
             ON CONFLICT (project_id, dedupe_key)
               WHERE kind='decision' AND answer_state='open'
             DO UPDATE SET updated_at=EXCLUDED.updated_at
             RETURNING id, project_id, question, decision_kind, answer_state, created_at, updated_at",
        )
        .bind(draft.id)
        .bind(draft.project_id)
        .bind(draft.board_stage_id)
        .bind(&draft.question)
        .bind(&draft.kind)
        .bind(Json(&draft.options))
        .bind(&draft.default_applied)
        .bind(&draft.blocking)
        .bind(&draft.audience)
        .bind(&draft.dedupe_key)
        .bind(draft.previous_decision_id)
        .bind(draft.created_at)
        .fetch_optional(&mut *tx)
        .await
        .map_err(super::constraint_err)?
        .ok_or(Error::ProjectNotFound(draft.project_id))?;
        let decision = map_decision(&row)?;
        sqlx::query(
            "INSERT INTO decision_evidence (project_id, decision_id, attempt_id, evidence, created_at)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(draft.project_id)
        .bind(decision.id)
        .bind(draft.attempt_id)
        .bind(Json(&draft.evidence))
        .bind(draft.created_at)
        .execute(&mut *tx)
        .await
        .map_err(super::constraint_err)?;
        for affected_id in &draft.affected_work_item_ids {
            sqlx::query(
                "INSERT INTO decision_affected_work_items (project_id, decision_id, affected_work_item_id)
                 VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            )
            .bind(draft.project_id)
            .bind(decision.id)
            .bind(affected_id)
            .execute(&mut *tx)
            .await
            .map_err(super::constraint_err)?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(decision)
    }

    pub async fn answer_decision(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
        answer: &str,
        resulting_work_item_ids: &[Uuid],
        at: DateTime<Utc>,
    ) -> Result<DecisionAnswerEvent> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row = sqlx::query(
            "SELECT wi.project_id, wi.answer_state, wi.audience
             FROM work_items wi JOIN projects p ON p.id=wi.project_id
             JOIN memberships m ON m.org_id=p.org_id AND m.subject=$2
             WHERE p.org_id=$1 AND wi.id=$3 AND wi.kind='decision' AND p.deleted_at IS NULL
             FOR UPDATE OF wi",
        )
        .bind(org_id)
        .bind(subject)
        .bind(decision_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .ok_or(Error::WorkItemNotFound(decision_id))?;
        let project_id: Uuid = row.try_get("project_id").map_err(db_err)?;
        let state: String = row.try_get("answer_state").map_err(db_err)?;
        let audience: String = row.try_get("audience").map_err(db_err)?;
        ensure_answerable(&state, &audience)?;
        validate_work_item_refs(&mut tx, project_id, resulting_work_item_ids).await?;
        let event = append_answer(
            &mut tx,
            NewAnswerEvent {
                org_id,
                project_id,
                decision_id,
                subject,
                answer,
                resulting_work_item_ids,
                at,
            },
        )
        .await?;
        set_answer(&mut tx, decision_id, project_id, subject, answer, at).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(event)
    }

    pub async fn answer_decisions(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_ids: &[Uuid],
        kind: &str,
        at: DateTime<Utc>,
    ) -> Result<Vec<DecisionAnswerEvent>> {
        if decision_ids.is_empty() || decision_ids.len() > MAX_BULK_DECISIONS {
            return Err(Error::InvalidRequest(format!(
                "bulk answer must contain between 1 and {MAX_BULK_DECISIONS} decisions"
            )));
        }
        if !matches!(kind, "wording-drift" | "default-applied") {
            return Err(Error::InvalidRequest(
                "unsupported bulk decision kind".into(),
            ));
        }
        let answer = if kind == "wording-drift" {
            "approved"
        } else {
            "acknowledged"
        };
        let mut ids = decision_ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        if ids.len() != decision_ids.len() {
            return Err(Error::InvalidRequest("decision ids must be unique".into()));
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let rows = sqlx::query(
            "SELECT wi.id, wi.project_id, wi.decision_kind, wi.answer_state, wi.audience
             FROM work_items wi JOIN projects p ON p.id=wi.project_id
             JOIN memberships m ON m.org_id=p.org_id AND m.subject=$2
             WHERE p.org_id=$1 AND wi.id=ANY($3) AND wi.kind='decision' AND p.deleted_at IS NULL
             ORDER BY wi.id FOR UPDATE OF wi",
        )
        .bind(org_id)
        .bind(subject)
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        if rows.len() != ids.len() {
            return Err(Error::WorkItemNotFound(
                ids.iter()
                    .find(|id| {
                        !rows
                            .iter()
                            .any(|row| row.try_get::<Uuid, _>("id").ok() == Some(**id))
                    })
                    .copied()
                    .unwrap_or_default(),
            ));
        }
        let mut events = Vec::with_capacity(rows.len());
        for row in rows {
            let id: Uuid = row.try_get("id").map_err(db_err)?;
            let project_id: Uuid = row.try_get("project_id").map_err(db_err)?;
            let actual_kind: String = row.try_get("decision_kind").map_err(db_err)?;
            let state: String = row.try_get("answer_state").map_err(db_err)?;
            let audience: String = row.try_get("audience").map_err(db_err)?;
            if actual_kind != kind {
                return Err(Error::InvalidRequest(format!(
                    "decision {id} has an unsupported kind"
                )));
            }
            ensure_answerable(&state, &audience)?;
            events.push(
                append_answer(
                    &mut tx,
                    NewAnswerEvent {
                        org_id,
                        project_id,
                        decision_id: id,
                        subject,
                        answer,
                        resulting_work_item_ids: &[],
                        at,
                    },
                )
                .await?,
            );
            set_answer(&mut tx, id, project_id, subject, answer, at).await?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(events)
    }

    pub async fn decision_history(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
    ) -> Result<DecisionHistory> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let decision_row = sqlx::query(
            "SELECT wi.id, wi.project_id, wi.question, wi.decision_kind, wi.answer_state, wi.created_at, wi.updated_at
             FROM work_items wi JOIN projects p ON p.id=wi.project_id
             JOIN memberships m ON m.org_id=p.org_id AND m.subject=$2
             WHERE p.org_id=$1 AND wi.id=$3 AND wi.kind='decision' AND p.deleted_at IS NULL",
        )
        .bind(org_id)
        .bind(subject)
        .bind(decision_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .ok_or(Error::WorkItemNotFound(decision_id))?;
        let decision = map_decision(&decision_row)?;
        let rows = sqlx::query(
            "SELECT id, org_id, project_id, decision_id, subject, answer, resulting_work_item_ids, created_at
             FROM decision_answer_events WHERE org_id=$1 AND decision_id=$2 ORDER BY seq",
        )
        .bind(org_id)
        .bind(decision_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let events = rows.iter().map(map_event).collect::<Result<Vec<_>>>()?;
        tx.commit().await.map_err(db_err)?;
        Ok(DecisionHistory { decision, events })
    }
}

fn validate_draft(draft: &DecisionDraft) -> Result<()> {
    if !matches!(
        draft.kind.as_str(),
        "direction" | "wording-drift" | "default-applied" | "spec-mismatch"
    ) {
        return Err(Error::InvalidRequest("unsupported decision kind".into()));
    }
    if !matches!(
        draft.audience.as_str(),
        "member" | "end-customer" | "operator"
    ) {
        return Err(Error::InvalidRequest(
            "unsupported decision audience".into(),
        ));
    }
    if draft.question.trim().is_empty()
        || draft.dedupe_key.trim().is_empty()
        || draft.blocking.trim().is_empty()
    {
        return Err(Error::InvalidRequest(
            "decision question, subject, and blocking level are required".into(),
        ));
    }
    Ok(())
}

fn ensure_answerable(state: &str, audience: &str) -> Result<()> {
    if state != "open" || audience != "member" {
        return Err(Error::Conflict(
            "decision is not open for member answers".into(),
        ));
    }
    Ok(())
}

async fn validate_work_item_refs(
    tx: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    item_ids: &[Uuid],
) -> Result<()> {
    let found: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT id) FROM work_items WHERE project_id=$1 AND id=ANY($2)",
    )
    .bind(project_id)
    .bind(item_ids)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)?;
    if found != item_ids.len() as i64 {
        return Err(Error::InvalidRequest(
            "resulting work items must belong to the decision project and be unique".into(),
        ));
    }
    Ok(())
}

async fn lock_project(tx: &mut Transaction<'_, Postgres>, project_id: Uuid) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
        .bind(project_id)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
    Ok(())
}

async fn append_answer(
    tx: &mut Transaction<'_, Postgres>,
    event: NewAnswerEvent<'_>,
) -> Result<DecisionAnswerEvent> {
    let row = sqlx::query(
        "INSERT INTO decision_answer_events
         (id, org_id, project_id, decision_id, subject, answer, resulting_work_item_ids, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         RETURNING id, org_id, project_id, decision_id, subject, answer, resulting_work_item_ids, created_at",
    )
    .bind(Uuid::new_v4())
    .bind(event.org_id)
    .bind(event.project_id)
    .bind(event.decision_id)
    .bind(event.subject)
    .bind(event.answer)
    .bind(event.resulting_work_item_ids)
    .bind(event.at)
    .fetch_one(&mut **tx)
    .await
    .map_err(super::constraint_err)?;
    map_event(&row)
}

async fn set_answer(
    tx: &mut Transaction<'_, Postgres>,
    decision_id: Uuid,
    project_id: Uuid,
    subject: &str,
    answer: &str,
    at: DateTime<Utc>,
) -> Result<()> {
    sqlx::query(
        "UPDATE work_items SET answer_state='answered', answer=$1, answered_by=$2,
         answered_at=$3, updated_at=$3 WHERE id=$4 AND project_id=$5",
    )
    .bind(answer)
    .bind(subject)
    .bind(at)
    .bind(decision_id)
    .bind(project_id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

fn map_decision(row: &sqlx::postgres::PgRow) -> Result<StoredDecision> {
    Ok(StoredDecision {
        id: row.try_get("id").map_err(db_err)?,
        project_id: row.try_get("project_id").map_err(db_err)?,
        question: row.try_get("question").map_err(db_err)?,
        kind: row.try_get("decision_kind").map_err(db_err)?,
        answer_state: row.try_get("answer_state").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
    })
}

fn map_event(row: &sqlx::postgres::PgRow) -> Result<DecisionAnswerEvent> {
    Ok(DecisionAnswerEvent {
        id: row.try_get("id").map_err(db_err)?,
        org_id: row.try_get("org_id").map_err(db_err)?,
        project_id: row.try_get("project_id").map_err(db_err)?,
        decision_id: row.try_get("decision_id").map_err(db_err)?,
        subject: row.try_get("subject").map_err(db_err)?,
        answer: row.try_get("answer").map_err(db_err)?,
        resulting_work_item_ids: row.try_get("resulting_work_item_ids").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::PostgresStore;
    use crate::test_support::TestDatabase;

    struct Fixture {
        _db: TestDatabase,
        store: PostgresStore,
        org: Uuid,
        foreign_org: Uuid,
        subject: String,
        project: Uuid,
        stage: Uuid,
        attempt: Uuid,
        foreign_attempt: Uuid,
    }

    async fn fixture() -> Fixture {
        let db = TestDatabase::start().await;
        let store = PostgresStore::connect(db.url()).await.unwrap();
        let org = Uuid::new_v4();
        let foreign_org = Uuid::new_v4();
        let subject = "member-1".to_owned();
        sqlx::query(
            "INSERT INTO orgs (id, slug, name, created_by, created_at, updated_at)
             VALUES ($1, 'decision-test', 'Decision test', 'member-1', now(), now()),
                    ($2, 'decision-other', 'Other', 'member-2', now(), now())",
        )
        .bind(org)
        .bind(foreign_org)
        .execute(&store.pool)
        .await
        .unwrap();
        for (org_id, member) in [(org, "member-1"), (foreign_org, "member-2")] {
            sqlx::query(
                "INSERT INTO memberships (org_id, subject, username, role, created_at)
                 VALUES ($1, $2, $2, 'member', now())",
            )
            .bind(org_id)
            .bind(member)
            .execute(&store.pool)
            .await
            .unwrap();
        }
        let project = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO projects
             (id, org_id, slug, name, repository_url, repository_origin, url, created_at, updated_at)
             VALUES ($1, $2, 'project', 'Project', 'file:///decision.git', 'managed', '/apps/test/project/', now(), now())",
        )
        .bind(project)
        .bind(org)
        .execute(&store.pool)
        .await
        .unwrap();
        let stage = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO board_stages (id, project_id, name, position, auto_start, created_at, updated_at)
             VALUES ($1, $2, 'Backlog', 0, false, now(), now())",
        )
        .bind(stage)
        .bind(project)
        .execute(&store.pool)
        .await
        .unwrap();
        let attempt = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO attempts
             (id, project_id, name, prompt, stage, logs, discovery_revision, created_at, updated_at)
             VALUES ($1, $2, 'Attempt', 'Prompt', 'deployed', '[]', 1, now(), now())",
        )
        .bind(attempt)
        .bind(project)
        .execute(&store.pool)
        .await
        .unwrap();
        let foreign_project = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO projects
             (id, org_id, slug, name, repository_url, repository_origin, url, created_at, updated_at)
             VALUES ($1, $2, 'other-project', 'Other project', 'file:///other.git', 'managed', '/apps/other/project/', now(), now())",
        )
        .bind(foreign_project)
        .bind(foreign_org)
        .execute(&store.pool)
        .await
        .unwrap();
        let foreign_attempt = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO attempts
             (id, project_id, name, prompt, stage, logs, discovery_revision, created_at, updated_at)
             VALUES ($1, $2, 'Other attempt', 'Prompt', 'deployed', '[]', 1, now(), now())",
        )
        .bind(foreign_attempt)
        .bind(foreign_project)
        .execute(&store.pool)
        .await
        .unwrap();
        Fixture {
            _db: db,
            store,
            org,
            foreign_org,
            subject,
            project,
            stage,
            attempt,
            foreign_attempt,
        }
    }

    fn draft(fixture: &Fixture, dedupe_key: &str) -> DecisionDraft {
        DecisionDraft {
            id: Uuid::new_v4(),
            project_id: fixture.project,
            board_stage_id: fixture.stage,
            question: "Which label should be used?".into(),
            kind: "wording-drift".into(),
            evidence: serde_json::json!({"text": "The spec uses two names."}),
            attempt_id: fixture.attempt,
            options: vec![serde_json::json!("Label A"), serde_json::json!("Label B")],
            default_applied: None,
            blocking: "normal".into(),
            audience: "member".into(),
            dedupe_key: dedupe_key.into(),
            previous_decision_id: None,
            affected_work_item_ids: Vec::new(),
            created_at: Utc::now(),
        }
    }

    #[tokio::test]
    async fn filing_deduplicates_and_answer_history_survives_reconnect() {
        let fixture = fixture().await;
        let first = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:one"))
            .await
            .unwrap();
        let duplicate = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:one"))
            .await
            .unwrap();
        assert_eq!(first.id, duplicate.id);
        let evidence_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM decision_evidence WHERE decision_id=$1")
                .bind(first.id)
                .fetch_one(&fixture.store.pool)
                .await
                .unwrap();
        assert_eq!(evidence_count, 2);

        fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                first.id,
                "Label A",
                &[],
                Utc::now(),
            )
            .await
            .unwrap();
        fixture.store.pool.close().await;
        let reopened = PostgresStore::connect(fixture._db.url()).await.unwrap();
        let history = reopened
            .decision_history(fixture.org, &fixture.subject, first.id)
            .await
            .unwrap();
        assert_eq!(history.decision.answer_state, "answered");
        assert_eq!(history.events.len(), 1);
        assert_eq!(history.events[0].subject, fixture.subject);
        assert!(history.events[0].resulting_work_item_ids.is_empty());
    }

    #[tokio::test]
    async fn decision_references_cannot_cross_projects_or_orgs() {
        let fixture = fixture().await;
        let mut bad = draft(&fixture, "scenario:bad");
        bad.attempt_id = fixture.foreign_attempt;
        let error = fixture.store.file_decision(&bad).await.unwrap_err();
        assert!(matches!(error, Error::Store(_)), "{error:?}");

        let valid = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:valid"))
            .await
            .unwrap();
        let error = fixture
            .store
            .answer_decision(
                fixture.foreign_org,
                "member-2",
                valid.id,
                "Label A",
                &[],
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::WorkItemNotFound(_)), "{error:?}");
        let state: String = sqlx::query_scalar("SELECT answer_state FROM work_items WHERE id=$1")
            .bind(valid.id)
            .fetch_one(&fixture.store.pool)
            .await
            .unwrap();
        assert_eq!(state, "open");
    }

    #[tokio::test]
    async fn invalid_bulk_answer_rolls_back_every_item_and_event() {
        let fixture = fixture().await;
        let first = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:first"))
            .await
            .unwrap();
        let mut other_kind = draft(&fixture, "scenario:second");
        other_kind.kind = "direction".into();
        let second = fixture.store.file_decision(&other_kind).await.unwrap();
        let error = fixture
            .store
            .answer_decisions(
                fixture.org,
                &fixture.subject,
                &[first.id, second.id],
                "wording-drift",
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::InvalidRequest(_)), "{error:?}");

        let states: Vec<String> =
            sqlx::query_scalar("SELECT answer_state FROM work_items WHERE id=ANY($1) ORDER BY id")
                .bind(vec![first.id, second.id])
                .fetch_all(&fixture.store.pool)
                .await
                .unwrap();
        assert_eq!(states, vec!["open", "open"]);
        let events: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM decision_answer_events WHERE decision_id=ANY($1)",
        )
        .bind(vec![first.id, second.id])
        .fetch_one(&fixture.store.pool)
        .await
        .unwrap();
        assert_eq!(events, 0);
    }
}
