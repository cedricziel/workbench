use super::{db_err, PostgresStore};
use crate::domain::{
    DecisionAnswerAction, DecisionAnswerCommand, DecisionAnswerEvent, DecisionOption,
    DecisionProducedReference, DiscoveryEntityKind, Priority,
};
use crate::{Error, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::types::Json;
use sqlx::{AssertSqlSafe, Postgres, Row, Transaction};
use uuid::Uuid;

pub const MAX_BULK_DECISIONS: usize = 50;
pub const MAX_RESULTING_WORK_ITEMS: usize = 50;
pub const MAX_DECISION_ANSWER_LENGTH: usize = 4_000;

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
pub struct FileDecisionResult {
    pub decision: StoredDecision,
    pub created: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenGateDecisionResult {
    pub decision: StoredDecision,
    pub attempt: crate::domain::Attempt,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionAnswerResult {
    pub event: DecisionAnswerEvent,
    pub project_id: Uuid,
    pub supersedes: Option<crate::domain::DecisionAnswerSupersedes>,
    pub attempt: Option<crate::domain::Attempt>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionHistory {
    pub decision: DecisionDetail,
    pub events: Vec<DecisionAnswerEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionGate {
    pub name: crate::domain::WorkflowGate,
    pub attempt_id: Uuid,
    pub attempt_stage: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionDetail {
    pub id: Uuid,
    pub project_id: Uuid,
    pub project_slug: String,
    pub project_name: String,
    pub title: String,
    pub question: String,
    pub kind: String,
    pub evidence: Vec<DecisionEvidenceDetail>,
    pub options: Vec<Value>,
    pub default_applied: Option<String>,
    pub blocking: String,
    pub audience: String,
    pub gate: Option<DecisionGate>,
    pub answer_state: String,
    pub answer: Option<String>,
    pub answered_by: Option<String>,
    pub answered_at: Option<DateTime<Utc>>,
    pub dedupe_key: String,
    pub previous_decision_id: Option<Uuid>,
    pub affected_work_items: Vec<DecisionAffectedWorkItem>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionEvidenceDetail {
    pub attempt_id: Option<Uuid>,
    pub evidence: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionAffectedWorkItem {
    pub id: Uuid,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionInboxItem {
    pub id: Uuid,
    pub project_id: Uuid,
    pub project_slug: String,
    pub project_name: String,
    pub question: String,
    pub kind: String,
    pub blocking: String,
    pub audience: String,
    pub gate: Option<DecisionGate>,
    pub options: Vec<Value>,
    pub default_applied: Option<String>,
    pub answer_state: String,
    pub evidence: Vec<Value>,
    pub source_attempt_ids: Vec<Uuid>,
    pub affected_work_item_ids: Vec<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionInboxGroup {
    pub blocking: String,
    pub kind: String,
    pub decisions: Vec<DecisionInboxItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionInbox {
    pub groups: Vec<DecisionInboxGroup>,
    pub answered_since_last_look: Vec<AnsweredSinceLastLook>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnsweredSinceLastLook {
    pub id: Uuid,
    pub project_id: Uuid,
    pub project_slug: String,
    pub project_name: String,
    pub question: String,
    pub kind: String,
    pub answered_by: String,
    pub answered_at: DateTime<Utc>,
}

struct NewAnswerEvent<'a> {
    org_id: Uuid,
    project_id: Uuid,
    decision_id: Uuid,
    subject: &'a str,
    command: &'a DecisionAnswerCommand,
    event_id: Uuid,
    produced: Vec<DecisionProducedReference>,
    supersedes: Option<crate::domain::DecisionAnswerSupersedes>,
}

impl PostgresStore {
    pub async fn decision_project_id(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
    ) -> Result<Uuid> {
        sqlx::query_scalar(
            "SELECT wi.project_id FROM work_items wi
             JOIN projects p ON p.id=wi.project_id
             JOIN memberships m ON m.org_id=p.org_id AND m.subject=$2
             WHERE p.org_id=$1 AND wi.id=$3 AND wi.kind='decision'
               AND p.deleted_at IS NULL",
        )
        .bind(org_id)
        .bind(subject)
        .bind(decision_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or(Error::WorkItemNotFound(decision_id))
    }

    pub async fn decision_inbox(
        &self,
        org_id: Uuid,
        subject: &str,
        mark_seen: bool,
    ) -> Result<DecisionInbox> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM orgs o JOIN memberships m ON m.org_id=o.id
             WHERE o.id=$1 AND o.deleted_at IS NULL AND m.subject=$2)",
        )
        .bind(org_id)
        .bind(subject)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        if !member {
            return Err(Error::OrgNotFound(org_id));
        }
        let rows = sqlx::query(
            "SELECT wi.id, wi.project_id, p.slug AS project_slug, p.name AS project_name,
                    wi.question, wi.decision_kind, wi.blocking, wi.audience, wi.options,
                    wi.default_applied, wi.answer_state, wi.created_at, wi.updated_at,
                    gd.gate, gd.attempt_id AS gate_attempt_id, a.stage AS gate_attempt_stage,
                    ds.seen_updated_at
             FROM work_items wi JOIN projects p ON p.id=wi.project_id
             LEFT JOIN attempt_gate_decisions gd ON gd.decision_id=wi.id
             LEFT JOIN attempts a ON a.id=gd.attempt_id
             LEFT JOIN decision_seen ds ON ds.org_id=p.org_id AND ds.subject=$2
                 AND ds.decision_id=wi.id
             WHERE p.org_id=$1 AND p.deleted_at IS NULL AND wi.kind='decision'
               AND wi.answer_state='open'
             ORDER BY CASE wi.blocking WHEN 'blocks-work' THEN 0
                       WHEN 'blocks-release' THEN 1 ELSE 2 END,
                      wi.decision_kind, p.slug, wi.created_at, wi.id",
        )
        .bind(org_id)
        .bind(subject)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let mut items = Vec::with_capacity(rows.len());
        let mut seen_updates = Vec::with_capacity(rows.len());
        for row in rows {
            let id: Uuid = row.try_get("id").map_err(db_err)?;
            let updated_at: DateTime<Utc> = row.try_get("updated_at").map_err(db_err)?;
            let seen_updated_at: Option<DateTime<Utc>> =
                row.try_get("seen_updated_at").map_err(db_err)?;
            let evidence_rows = sqlx::query(
                "SELECT attempt_id, evidence FROM decision_evidence WHERE decision_id=$1 ORDER BY seq",
            )
            .bind(id)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
            let affected_work_item_ids = sqlx::query_scalar(
                "SELECT affected_work_item_id FROM decision_affected_work_items
                 WHERE decision_id=$1 ORDER BY affected_work_item_id",
            )
            .bind(id)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
            let mut source_attempt_ids: Vec<Uuid> = Vec::new();
            for evidence_row in &evidence_rows {
                let attempt_id: Option<Uuid> =
                    evidence_row.try_get("attempt_id").map_err(db_err)?;
                if let Some(attempt_id) = attempt_id {
                    if !source_attempt_ids.contains(&attempt_id) {
                        source_attempt_ids.push(attempt_id);
                    }
                }
            }
            items.push(DecisionInboxItem {
                id,
                project_id: row.try_get("project_id").map_err(db_err)?,
                project_slug: row.try_get("project_slug").map_err(db_err)?,
                project_name: row.try_get("project_name").map_err(db_err)?,
                question: row.try_get("question").map_err(db_err)?,
                kind: row.try_get("decision_kind").map_err(db_err)?,
                blocking: row.try_get("blocking").map_err(db_err)?,
                audience: row.try_get("audience").map_err(db_err)?,
                gate: decision_gate_from_row(&row)?,
                options: row
                    .try_get::<Json<Vec<Value>>, _>("options")
                    .map_err(db_err)?
                    .0,
                default_applied: row.try_get("default_applied").map_err(db_err)?,
                answer_state: row.try_get("answer_state").map_err(db_err)?,
                evidence: evidence_rows
                    .iter()
                    .map(|row| {
                        row.try_get::<Json<Value>, _>("evidence")
                            .map(|value| value.0)
                            .map_err(db_err)
                    })
                    .collect::<Result<_>>()?,
                source_attempt_ids,
                affected_work_item_ids,
                created_at: row.try_get("created_at").map_err(db_err)?,
                changed: seen_updated_at.is_none_or(|seen| updated_at != seen),
                updated_at,
            });
            seen_updates.push((id, updated_at));
        }

        let answered_rows = sqlx::query(
            "SELECT wi.id, wi.project_id, p.slug AS project_slug, p.name AS project_name,
                    wi.question, wi.decision_kind, wi.answered_by, wi.answered_at,
                    wi.updated_at
             FROM work_items wi JOIN projects p ON p.id=wi.project_id
             JOIN decision_seen ds ON ds.org_id=p.org_id AND ds.subject=$2
                 AND ds.decision_id=wi.id
             WHERE p.org_id=$1 AND p.deleted_at IS NULL AND wi.kind='decision'
               AND wi.answer_state='answered' AND ds.seen_updated_at <> wi.updated_at
             ORDER BY wi.answered_at, wi.id",
        )
        .bind(org_id)
        .bind(subject)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let mut answered_since_last_look = Vec::with_capacity(answered_rows.len());
        for row in answered_rows {
            let id: Uuid = row.try_get("id").map_err(db_err)?;
            let updated_at: DateTime<Utc> = row.try_get("updated_at").map_err(db_err)?;
            answered_since_last_look.push(AnsweredSinceLastLook {
                id,
                project_id: row.try_get("project_id").map_err(db_err)?,
                project_slug: row.try_get("project_slug").map_err(db_err)?,
                project_name: row.try_get("project_name").map_err(db_err)?,
                question: row.try_get("question").map_err(db_err)?,
                kind: row.try_get("decision_kind").map_err(db_err)?,
                answered_by: row.try_get("answered_by").map_err(db_err)?,
                answered_at: row.try_get("answered_at").map_err(db_err)?,
            });
            seen_updates.push((id, updated_at));
        }
        if mark_seen {
            for (decision_id, seen_updated_at) in seen_updates {
                sqlx::query(
                    "INSERT INTO decision_seen (org_id, subject, decision_id, seen_updated_at)
                     VALUES ($1, $2, $3, $4)
                     ON CONFLICT (org_id, subject, decision_id)
                     DO UPDATE SET seen_updated_at=EXCLUDED.seen_updated_at",
                )
                .bind(org_id)
                .bind(subject)
                .bind(decision_id)
                .bind(seen_updated_at)
                .execute(&mut *tx)
                .await
                .map_err(db_err)?;
            }
        }
        tx.commit().await.map_err(db_err)?;
        let mut groups: Vec<DecisionInboxGroup> = Vec::new();
        for decision in items {
            if groups.last().is_none_or(|group| {
                group.blocking != decision.blocking || group.kind != decision.kind
            }) {
                groups.push(DecisionInboxGroup {
                    blocking: decision.blocking.clone(),
                    kind: decision.kind.clone(),
                    decisions: Vec::new(),
                });
            }
            groups
                .last_mut()
                .expect("group was inserted")
                .decisions
                .push(decision);
        }
        Ok(DecisionInbox {
            groups,
            answered_since_last_look,
        })
    }

    pub async fn file_decision(&self, draft: &DecisionDraft) -> Result<FileDecisionResult> {
        self.file_decisions(std::slice::from_ref(draft))
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| Error::Store("decision filing returned no result".into()))
    }

    pub async fn file_decisions(
        &self,
        drafts: &[DecisionDraft],
    ) -> Result<Vec<FileDecisionResult>> {
        for draft in drafts {
            validate_draft(draft)?;
        }
        if drafts.is_empty() {
            return Ok(Vec::new());
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let results = file_decisions_in_tx(&mut tx, drafts).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(results)
    }

    pub async fn open_gate_decision(
        &self,
        draft: &DecisionDraft,
        gate: crate::domain::WorkflowGate,
        waiting_stage: crate::domain::Stage,
        checkpoint: crate::domain::GateCheckpoint,
    ) -> Result<OpenGateDecisionResult> {
        validate_draft(draft)?;
        let expected = match gate {
            crate::domain::WorkflowGate::Spec => crate::domain::Stage::AwaitingSpec,
            crate::domain::WorkflowGate::Preview => crate::domain::Stage::AwaitingPreview,
            crate::domain::WorkflowGate::OperatorReview => {
                crate::domain::Stage::AwaitingOperatorReview
            }
            crate::domain::WorkflowGate::Promote => crate::domain::Stage::AwaitingPromote,
        };
        let expected_audience = if gate == crate::domain::WorkflowGate::OperatorReview {
            "operator"
        } else {
            "member"
        };
        let expected_blocking = if gate == crate::domain::WorkflowGate::Spec {
            "blocks-work"
        } else {
            "blocks-release"
        };
        let has_verdict = |value: &str| {
            draft
                .options
                .iter()
                .any(|option| option.get("value").and_then(Value::as_str) == Some(value))
        };
        if draft.kind != "direction"
            || draft.audience != expected_audience
            || draft.blocking != expected_blocking
            || waiting_stage != expected
            || !has_verdict("proceed")
            || !has_verdict("stop")
        {
            return Err(Error::InvalidRequest(
                "invalid workflow gate decision".into(),
            ));
        }
        let dedupe_key = crate::domain::decision_dedupe_key(
            crate::domain::DecisionKind::Direction,
            Some(&format!("gate:{}:{}", draft.attempt_id, gate.as_str())),
            None,
            "",
        );
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let project_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id=$1 AND deleted_at IS NULL)",
        )
        .bind(draft.project_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        if !project_exists {
            return Err(Error::ProjectNotFound(draft.project_id));
        }
        let stage = sqlx::query(
            "SELECT auto_start FROM board_stages WHERE id=$1 AND project_id=$2 FOR UPDATE",
        )
        .bind(draft.board_stage_id)
        .bind(draft.project_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        .ok_or(Error::BoardStageNotFound(draft.board_stage_id))?;
        if stage.try_get::<bool, _>("auto_start").map_err(db_err)? {
            return Err(Error::Conflict(
                "decisions cannot be filed into an auto-start stage".into(),
            ));
        }
        validate_work_item_refs(&mut tx, draft.project_id, &draft.affected_work_item_ids).await?;
        let mut item_ids = super::lock_item_ids(&mut tx, draft.board_stage_id).await?;
        let position = item_ids.len() as i32;
        let row = sqlx::query(
            "INSERT INTO work_items
             (id, project_id, board_stage_id, title, kind, position, decision_kind,
              question, options, default_applied, blocking, audience, answer_state,
              dedupe_key, created_at, updated_at)
             VALUES ($1, $2, $3, $4, 'decision', $5, 'direction', $4, $6, $7,
                     $8, $9, 'open', $10, $11, $11)
             RETURNING id, project_id, question, decision_kind, answer_state, created_at, updated_at",
        )
        .bind(draft.id)
        .bind(draft.project_id)
        .bind(draft.board_stage_id)
        .bind(&draft.question)
        .bind(position)
        .bind(Json(&draft.options))
        .bind(&draft.default_applied)
        .bind(&draft.blocking)
        .bind(&draft.audience)
        .bind(&dedupe_key)
        .bind(draft.created_at)
        .fetch_one(&mut *tx)
        .await
        .map_err(super::constraint_err)?;
        let decision = map_decision(&row)?;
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
        sqlx::query(
            "INSERT INTO attempt_gate_decisions (decision_id, project_id, attempt_id, gate, created_at)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(decision.id)
        .bind(draft.project_id)
        .bind(draft.attempt_id)
        .bind(gate.as_str())
        .bind(draft.created_at)
        .execute(&mut *tx)
        .await
        .map_err(super::constraint_err)?;
        let now = draft.created_at.to_rfc3339();
        let row = sqlx::query(AssertSqlSafe(format!(
            "UPDATE attempts SET stage=$1, gate_decision_id=$2, gate_checkpoint=$3,
                    logs=logs || jsonb_build_array(jsonb_build_object(
                      'at', $4::text, 'message', $7::text)),
                    updated_at=$4::text::timestamptz WHERE id=$5 AND project_id=$6
                    AND stage IN ('specifying', 'generating', 'building', 'deploying')
             RETURNING {}",
            super::ATTEMPT_COLUMNS
        )))
        .bind(waiting_stage.as_str())
        .bind(decision.id)
        .bind(Json(&checkpoint))
        .bind(&now)
        .bind(draft.attempt_id)
        .bind(draft.project_id)
        .bind(format!("waiting at {} workflow gate", gate.as_str()))
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(row) = row else {
            return Err(Error::Conflict(
                "attempt is not at an open gate checkpoint".into(),
            ));
        };
        let attempt = super::attempt_from_row(&row)?;
        item_ids.push(decision.id);
        super::renumber_items(&mut tx, &item_ids).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(OpenGateDecisionResult { decision, attempt })
    }

    pub async fn answer_decision(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
        command: &DecisionAnswerCommand,
        _at: DateTime<Utc>,
    ) -> Result<DecisionAnswerResult> {
        if command.actor_context.is_some() {
            return Err(Error::InvalidRequest(
                "member answers cannot supply customer sheet attribution".into(),
            ));
        }
        let answer = command.answer.as_str();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row = sqlx::query(
            "SELECT wi.project_id, wi.answer_state, wi.audience, wi.decision_kind,
                    wi.previous_decision_id, m.role,
                    gd.gate, gd.attempt_id
             FROM work_items wi JOIN projects p ON p.id=wi.project_id
             JOIN memberships m ON m.org_id=p.org_id AND m.subject=$2
             LEFT JOIN attempt_gate_decisions gd ON gd.decision_id=wi.id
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
        if answer.trim().is_empty() || answer.len() > MAX_DECISION_ANSWER_LENGTH {
            tx.commit().await.map_err(db_err)?;
            return Err(Error::InvalidRequest(format!(
                "answer must contain between 1 and {MAX_DECISION_ANSWER_LENGTH} bytes"
            )));
        }
        let project_id: Uuid = row.try_get("project_id").map_err(db_err)?;
        let state: String = row.try_get("answer_state").map_err(db_err)?;
        let audience: String = row.try_get("audience").map_err(db_err)?;
        let decision_kind: String = row.try_get("decision_kind").map_err(db_err)?;
        let previous_decision_id: Option<Uuid> =
            row.try_get("previous_decision_id").map_err(db_err)?;
        let role: String = row.try_get("role").map_err(db_err)?;
        let gate: Option<String> = row.try_get("gate").map_err(db_err)?;
        let gate_attempt_id: Option<Uuid> = row.try_get("attempt_id").map_err(db_err)?;
        let attempt_stage: Option<String> = if let Some(attempt_id) = gate_attempt_id {
            sqlx::query_scalar("SELECT stage FROM attempts WHERE id=$1 FOR UPDATE")
                .bind(attempt_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?
        } else {
            None
        };
        if let Some(gate) = &gate {
            if state != "open" {
                return Err(Error::Conflict("workflow gate is already answered".into()));
            }
            if !matches!(answer, "proceed" | "stop") {
                return Err(Error::InvalidRequest(
                    "workflow gate answer must be proceed or stop".into(),
                ));
            }
            let needs_operator = gate == "operator-review";
            if (needs_operator
                && (audience != "operator" || !matches!(role.as_str(), "admin" | "owner")))
                || (!needs_operator && audience != "member")
            {
                return Err(Error::Forbidden(
                    "not authorized to answer this workflow gate".into(),
                ));
            }
        } else {
            if state == "answered" {
                let existing = sqlx::query(
                    "SELECT id, org_id, project_id, decision_id, subject, answer,
                            action, normalized_input, produced, actor_context, created_at
                     FROM decision_answer_events WHERE decision_id=$1 AND subject=$2
                     ORDER BY seq LIMIT 1",
                )
                .bind(decision_id)
                .bind(subject)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
                if let Some(existing) = existing {
                    let mut event = map_event(&existing)?;
                    if event.answer == command.answer
                        && event.action == command.action
                        && event.normalized_input == command.normalized_input
                        && event.actor_context == command.actor_context
                        && answer_outputs_match(&mut tx, &event, command).await?
                    {
                        event.supersedes =
                            latest_answer_reference(&mut tx, previous_decision_id).await?;
                        tx.commit().await.map_err(db_err)?;
                        return Ok(DecisionAnswerResult {
                            supersedes: event.supersedes.clone(),
                            event,
                            project_id,
                            attempt: None,
                        });
                    }
                }
                return Err(Error::Conflict("decision is already answered".into()));
            }
            ensure_answerable(&state, &audience)?;
        }
        if decision_kind == "direction" && command.action != DecisionAnswerAction::None {
            return Err(Error::InvalidRequest(
                "direction decisions cannot propagate outputs".into(),
            ));
        }
        validate_answer_command(command)?;
        validate_produced_references(
            &mut tx,
            project_id,
            decision_id,
            &command.discovery_references,
        )
        .await?;
        if (command.action == DecisionAnswerAction::DiscoveryBatch)
            != !command.discovery_operations.is_empty()
            || !command.discovery_references.is_empty() && !command.discovery_operations.is_empty()
        {
            return Err(Error::InvalidRequest(
                "discovery_batch answers require typed discovery operations".into(),
            ));
        }
        validate_discovery_operation_scope(&command.discovery_operations, org_id, project_id)?;
        let event_id = Uuid::new_v4();
        let mut produced = if command.action == DecisionAnswerAction::DiscoveryBatch {
            if !command.work_items.is_empty() {
                return Err(Error::InvalidRequest(
                    "discovery_batch cannot create board items".into(),
                ));
            }
            self.apply_discovery_batch_in_tx(&mut tx, &command.discovery_operations, Some(subject))
                .await?
        } else {
            insert_answer_work_items(
                &mut tx,
                project_id,
                decision_id,
                event_id,
                &command.work_items,
            )
            .await?
        };
        produced.extend(command.discovery_references.iter().cloned());
        if produced.is_empty() {
            produced.push(DecisionProducedReference::NoAction);
        }
        validate_action_produced(command.action, &produced)?;
        let supersedes = latest_answer_reference(&mut tx, previous_decision_id).await?;
        let event = append_answer(
            &mut tx,
            NewAnswerEvent {
                org_id,
                project_id,
                decision_id,
                subject,
                command,
                event_id,
                produced,
                supersedes: supersedes.clone(),
            },
        )
        .await?;
        set_answer(&mut tx, decision_id, project_id, subject, answer).await?;
        let mut updated_attempt = None;
        if let (Some(gate), Some(attempt_id)) = (gate, gate_attempt_id) {
            let next_stage = if answer == "proceed" {
                "queued"
            } else {
                "failed"
            };
            let reason = format!("stopped at workflow gate: {gate}");
            let now = crate::domain::now().to_rfc3339();
            let updated = sqlx::query(AssertSqlSafe(format!(
                "UPDATE attempts SET stage=$1, error=CASE WHEN $1='failed' THEN $2 ELSE error END,
                        gate_decision_id=CASE WHEN $1='queued' THEN NULL ELSE gate_decision_id END,
                        gate_checkpoint=CASE WHEN $1='failed' THEN NULL ELSE gate_checkpoint END,
                        logs=logs || jsonb_build_array(jsonb_build_object(
                          'at', $4::text, 'message', $3::text)),
                        updated_at=$5::text::timestamptz
                 WHERE id=$6 AND project_id=$7 AND gate_decision_id=$8
                   AND stage IN ('awaiting_spec', 'awaiting_preview',
                                 'awaiting_operator_review', 'awaiting_promote')
                 RETURNING {}",
                super::ATTEMPT_COLUMNS
            )))
            .bind(next_stage)
            .bind(&reason)
            .bind(if answer == "proceed" {
                format!("resumed after {gate} gate")
            } else {
                reason
            })
            .bind(&now)
            .bind(&now)
            .bind(attempt_id)
            .bind(project_id)
            .bind(decision_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
            if let Some(updated) = updated {
                updated_attempt = Some(super::attempt_from_row(&updated)?);
                if answer == "stop" {
                    super::usage::release_attempt_reservations(&mut tx, &[attempt_id], Utc::now())
                        .await?;
                }
                sqlx::query("SELECT pg_notify($1, '')")
                    .bind(super::NOTIFY_CHANNEL)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_err)?;
            } else if !attempt_stage
                .as_deref()
                .is_some_and(|stage| matches!(stage, "failed" | "deployed"))
            {
                return Err(Error::Conflict(
                    "attempt is no longer waiting at this gate".into(),
                ));
            }
        }
        tx.commit().await.map_err(db_err)?;
        Ok(DecisionAnswerResult {
            event,
            project_id,
            supersedes,
            attempt: updated_attempt,
        })
    }

    pub async fn answer_customer_decision(
        &self,
        digest: &str,
        decision_id: Uuid,
        answer: &str,
    ) -> Result<DecisionAnswerResult> {
        let command = DecisionAnswerCommand {
            answer: answer.to_owned(),
            action: DecisionAnswerAction::None,
            normalized_input: serde_json::Value::Null,
            work_items: Vec::new(),
            discovery_references: Vec::new(),
            discovery_operations: Vec::new(),
            actor_context: None,
        };
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let link = sqlx::query(
            "SELECT s.project_id, s.id AS sheet_id, s.contact_id, p.org_id
             FROM customer_sheet_links l
             JOIN customer_sheets s ON s.id=l.sheet_id
             JOIN projects p ON p.id=s.project_id
             JOIN orgs o ON o.id=p.org_id
             WHERE l.digest=$1 AND l.revoked_at IS NULL AND l.expires_at>now()
               AND s.expires_at>now() AND p.deleted_at IS NULL AND o.deleted_at IS NULL
             FOR UPDATE OF l",
        )
        .bind(digest)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(link) = link else {
            return Err(Error::WorkItemNotFound(decision_id));
        };
        let now = chrono::Utc::now();
        let recent = sqlx::query(
            "SELECT COUNT(*)::bigint AS count, MIN(requested_at) AS oldest
             FROM customer_sheet_links l,
                  LATERAL unnest(l.request_times) AS recent(requested_at)
             WHERE l.digest=$1 AND recent.requested_at > $2 - interval '1 hour'",
        )
        .bind(digest)
        .bind(now)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        let recent_count: i64 = recent.try_get("count").map_err(db_err)?;
        if recent_count >= 60 {
            let oldest: DateTime<Utc> = recent.try_get("oldest").map_err(db_err)?;
            let retry_after = (oldest + chrono::Duration::hours(1) - now)
                .num_seconds()
                .max(1) as u64;
            return Err(Error::RateLimited { retry_after });
        }
        sqlx::query(
            "UPDATE customer_sheet_links l
             SET request_times=array_append(
                 ARRAY(SELECT recent.requested_at FROM unnest(l.request_times) AS recent(requested_at)
                       WHERE recent.requested_at > $2 - interval '1 hour'), $2)
             WHERE l.digest=$1",
        )
        .bind(digest)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        if answer.trim().is_empty() || answer.len() > MAX_DECISION_ANSWER_LENGTH {
            tx.commit().await.map_err(db_err)?;
            return Err(Error::InvalidRequest(format!(
                "answer must contain between 1 and {MAX_DECISION_ANSWER_LENGTH} bytes"
            )));
        }
        let project_id: Uuid = link.try_get("project_id").map_err(db_err)?;
        let org_id: Uuid = link.try_get("org_id").map_err(db_err)?;
        let sheet_id: Uuid = link.try_get("sheet_id").map_err(db_err)?;
        let contact_id: Uuid = link.try_get("contact_id").map_err(db_err)?;
        let row = sqlx::query(
            "SELECT wi.answer_state, wi.audience, wi.previous_decision_id
             FROM work_items wi
             WHERE wi.project_id=$1 AND wi.id=$2 AND wi.kind='decision'
               AND EXISTS (SELECT 1 FROM customer_sheets s,
                           LATERAL jsonb_array_elements(s.decisions) d
                           WHERE s.id=$3 AND d->>'decision_id'=$2::text)
             FOR UPDATE OF wi",
        )
        .bind(project_id)
        .bind(decision_id)
        .bind(sheet_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(row) = row else {
            tx.commit().await.map_err(db_err)?;
            return Err(Error::WorkItemNotFound(decision_id));
        };
        let state: String = row.try_get("answer_state").map_err(db_err)?;
        let audience: String = row.try_get("audience").map_err(db_err)?;
        if state != "open" {
            tx.commit().await.map_err(db_err)?;
            return Err(Error::Conflict("decision is already answered".into()));
        }
        if audience != "customer" {
            tx.commit().await.map_err(db_err)?;
            return Err(Error::Forbidden(
                "customer sheet cannot answer this decision".into(),
            ));
        }
        let previous_decision_id: Option<Uuid> =
            row.try_get("previous_decision_id").map_err(db_err)?;
        validate_answer_command(&command)?;
        let actor_context = crate::domain::DecisionAnswerActorContext {
            contact_id,
            sheet_id,
        };
        let external_command = DecisionAnswerCommand {
            actor_context: Some(actor_context),
            ..command
        };
        let event_id = Uuid::new_v4();
        let produced = vec![DecisionProducedReference::NoAction];
        let supersedes = latest_answer_reference(&mut tx, previous_decision_id).await?;
        let subject = format!("customer-sheet:{sheet_id}:{contact_id}");
        let event = append_answer(
            &mut tx,
            NewAnswerEvent {
                org_id,
                project_id,
                decision_id,
                subject: &subject,
                command: &external_command,
                event_id,
                produced,
                supersedes: supersedes.clone(),
            },
        )
        .await?;
        set_answer(&mut tx, decision_id, project_id, &subject, answer).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(DecisionAnswerResult {
            event,
            supersedes,
            project_id,
            attempt: None,
        })
    }

    pub async fn answer_decisions(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_ids: &[Uuid],
        kind: &str,
        _at: DateTime<Utc>,
    ) -> Result<Vec<DecisionAnswerEvent>> {
        if decision_ids.is_empty() {
            return Err(Error::InvalidRequest(
                "bulk answer must contain at least one decision".into(),
            ));
        }
        if decision_ids.len() > MAX_BULK_DECISIONS {
            return Err(Error::DecisionBulkFailures {
                failures: decision_ids
                    .iter()
                    .map(|id| crate::error::DecisionBulkFailure {
                        id: *id,
                        reason: format!(
                            "bulk answer must contain at most {MAX_BULK_DECISIONS} decisions"
                        ),
                    })
                    .collect(),
                conflict: false,
            });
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
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let member: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM orgs o JOIN memberships m ON m.org_id=o.id
             WHERE o.id=$1 AND o.deleted_at IS NULL AND m.subject=$2)",
        )
        .bind(org_id)
        .bind(subject)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        if !member {
            return Err(Error::OrgNotFound(org_id));
        }
        let rows = sqlx::query(
            "SELECT wi.id, wi.project_id, wi.kind, wi.decision_kind, wi.answer_state,
                    wi.audience, wi.previous_decision_id
             FROM work_items wi JOIN projects p ON p.id=wi.project_id
             JOIN memberships m ON m.org_id=p.org_id AND m.subject=$2
             WHERE p.org_id=$1 AND wi.id=ANY($3) AND p.deleted_at IS NULL
             ORDER BY wi.id FOR UPDATE OF wi",
        )
        .bind(org_id)
        .bind(subject)
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let mut seen_ids = std::collections::HashSet::new();
        let mut invalid = Vec::new();
        for id in decision_ids {
            if !seen_ids.insert(*id) {
                invalid.push(crate::error::DecisionBulkFailure {
                    id: *id,
                    reason: "duplicate decision id".into(),
                });
                continue;
            }
            let Some(row) = rows
                .iter()
                .find(|row| row.try_get::<Uuid, _>("id").ok() == Some(*id))
            else {
                invalid.push(crate::error::DecisionBulkFailure {
                    id: *id,
                    reason: "not found".into(),
                });
                continue;
            };
            let item_kind: String = row.try_get("kind").map_err(db_err)?;
            if item_kind != "decision" {
                invalid.push(crate::error::DecisionBulkFailure {
                    id: *id,
                    reason: "not a decision".into(),
                });
                continue;
            }
            let decision_kind: String = row.try_get("decision_kind").map_err(db_err)?;
            if decision_kind != kind {
                invalid.push(crate::error::DecisionBulkFailure {
                    id: *id,
                    reason: "wrong decision kind".into(),
                });
                continue;
            }
            let state: String = row.try_get("answer_state").map_err(db_err)?;
            let audience: String = row.try_get("audience").map_err(db_err)?;
            if state == "answered" {
                invalid.push(crate::error::DecisionBulkFailure {
                    id: *id,
                    reason: "already answered".into(),
                });
            } else if audience != "member" {
                invalid.push(crate::error::DecisionBulkFailure {
                    id: *id,
                    reason: "not answerable".into(),
                });
            }
        }
        if !invalid.is_empty() {
            return Err(Error::DecisionBulkFailures {
                failures: invalid,
                conflict: true,
            });
        }
        let mut events = Vec::with_capacity(decision_ids.len());
        for id in decision_ids {
            let row = rows
                .iter()
                .find(|row| row.try_get::<Uuid, _>("id").ok() == Some(*id))
                .ok_or(Error::WorkItemNotFound(*id))?;
            let project_id: Uuid = row.try_get("project_id").map_err(db_err)?;
            let previous_decision_id: Option<Uuid> =
                row.try_get("previous_decision_id").map_err(db_err)?;
            let supersedes = latest_answer_reference(&mut tx, previous_decision_id).await?;
            events.push(
                append_answer(
                    &mut tx,
                    NewAnswerEvent {
                        org_id,
                        project_id,
                        decision_id: *id,
                        subject,
                        command: &DecisionAnswerCommand::no_action(answer),
                        event_id: Uuid::new_v4(),
                        produced: vec![DecisionProducedReference::NoAction],
                        supersedes,
                    },
                )
                .await?,
            );
            set_answer(&mut tx, *id, project_id, subject, answer).await?;
        }
        tx.commit().await.map_err(db_err)?;
        Ok(events)
    }

    pub async fn decision_kind(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
    ) -> Result<String> {
        sqlx::query_scalar(
            "SELECT wi.decision_kind FROM work_items wi
             JOIN projects p ON p.id=wi.project_id
             JOIN memberships m ON m.org_id=p.org_id AND m.subject=$2
             WHERE p.org_id=$1 AND wi.id=$3 AND wi.kind='decision' AND p.deleted_at IS NULL",
        )
        .bind(org_id)
        .bind(subject)
        .bind(decision_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?
        .ok_or(Error::WorkItemNotFound(decision_id))
    }

    pub async fn decision_history(
        &self,
        org_id: Uuid,
        subject: &str,
        decision_id: Uuid,
    ) -> Result<DecisionHistory> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let decision_row = sqlx::query(
            "SELECT wi.id, wi.project_id, p.slug AS project_slug, p.name AS project_name,
                    wi.title, wi.question, wi.decision_kind, wi.options, wi.default_applied,
                    wi.blocking, wi.audience, wi.answer_state, wi.answer, wi.answered_by,
                    wi.answered_at, wi.dedupe_key, wi.previous_decision_id,
                    wi.created_at, wi.updated_at,
                    gd.gate, gd.attempt_id AS gate_attempt_id, a.stage AS gate_attempt_stage
             FROM work_items wi JOIN projects p ON p.id=wi.project_id
             LEFT JOIN attempt_gate_decisions gd ON gd.decision_id=wi.id
             LEFT JOIN attempts a ON a.id=gd.attempt_id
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
        let evidence_rows = sqlx::query(
            "SELECT attempt_id, evidence, created_at FROM decision_evidence
             WHERE decision_id=$1 ORDER BY seq",
        )
        .bind(decision_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let mut evidence = Vec::new();
        for row in evidence_rows {
            let attempt_id: Option<Uuid> = row.try_get("attempt_id").map_err(db_err)?;
            let created_at = row.try_get("created_at").map_err(db_err)?;
            let entries = match row.try_get::<Json<Value>, _>("evidence").map_err(db_err)?.0 {
                Value::Array(entries) => entries,
                entry => vec![entry],
            };
            evidence.extend(entries.into_iter().map(|evidence| DecisionEvidenceDetail {
                attempt_id,
                evidence,
                created_at,
            }));
        }
        let affected_rows = sqlx::query(
            "SELECT wi.id, wi.title FROM decision_affected_work_items affected
             JOIN work_items wi ON wi.project_id=affected.project_id
               AND wi.id=affected.affected_work_item_id
             WHERE affected.decision_id=$1 ORDER BY wi.seq",
        )
        .bind(decision_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let affected_work_items = affected_rows
            .iter()
            .map(|row| {
                Ok(DecisionAffectedWorkItem {
                    id: row.try_get("id").map_err(db_err)?,
                    title: row.try_get("title").map_err(db_err)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let decision = DecisionDetail {
            id: decision_row.try_get("id").map_err(db_err)?,
            project_id: decision_row.try_get("project_id").map_err(db_err)?,
            project_slug: decision_row.try_get("project_slug").map_err(db_err)?,
            project_name: decision_row.try_get("project_name").map_err(db_err)?,
            title: decision_row.try_get("title").map_err(db_err)?,
            question: decision_row.try_get("question").map_err(db_err)?,
            kind: decision_row.try_get("decision_kind").map_err(db_err)?,
            evidence,
            options: decision_row
                .try_get::<Json<Vec<Value>>, _>("options")
                .map_err(db_err)?
                .0,
            default_applied: decision_row.try_get("default_applied").map_err(db_err)?,
            blocking: decision_row.try_get("blocking").map_err(db_err)?,
            audience: decision_row.try_get("audience").map_err(db_err)?,
            gate: decision_gate_from_row(&decision_row)?,
            answer_state: decision_row.try_get("answer_state").map_err(db_err)?,
            answer: decision_row.try_get("answer").map_err(db_err)?,
            answered_by: decision_row.try_get("answered_by").map_err(db_err)?,
            answered_at: decision_row.try_get("answered_at").map_err(db_err)?,
            dedupe_key: decision_row.try_get("dedupe_key").map_err(db_err)?,
            previous_decision_id: decision_row
                .try_get("previous_decision_id")
                .map_err(db_err)?,
            affected_work_items,
            created_at: decision_row.try_get("created_at").map_err(db_err)?,
            updated_at: decision_row.try_get("updated_at").map_err(db_err)?,
        };
        let rows = sqlx::query(
            "SELECT id, org_id, project_id, decision_id, subject, answer,
                    action, normalized_input, produced, actor_context, created_at
             FROM decision_answer_events WHERE org_id=$1 AND decision_id=$2 ORDER BY seq",
        )
        .bind(org_id)
        .bind(decision_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let mut events = rows.iter().map(map_event).collect::<Result<Vec<_>>>()?;
        if let Some(previous_decision_id) = decision.previous_decision_id {
            let supersedes = latest_answer_reference(&mut tx, Some(previous_decision_id)).await?;
            if let Some(event) = events.last_mut() {
                event.supersedes = supersedes;
            }
        }
        tx.commit().await.map_err(db_err)?;
        Ok(DecisionHistory { decision, events })
    }
}

fn decision_gate_from_row(row: &sqlx::postgres::PgRow) -> Result<Option<DecisionGate>> {
    let gate: Option<String> = row.try_get("gate").map_err(db_err)?;
    let attempt_id: Option<Uuid> = row.try_get("gate_attempt_id").map_err(db_err)?;
    let attempt_stage: Option<String> = row.try_get("gate_attempt_stage").map_err(db_err)?;
    match (gate, attempt_id) {
        (None, None) => Ok(None),
        (Some(name), Some(attempt_id)) => {
            let name = match name.as_str() {
                "spec" => crate::domain::WorkflowGate::Spec,
                "preview" => crate::domain::WorkflowGate::Preview,
                "operator-review" => crate::domain::WorkflowGate::OperatorReview,
                "promote" => crate::domain::WorkflowGate::Promote,
                _ => return Err(Error::Store(format!("unknown workflow gate {name}"))),
            };
            Ok(Some(DecisionGate {
                name,
                attempt_id,
                attempt_stage,
            }))
        }
        _ => Err(Error::Store(
            "incomplete workflow gate decision link".into(),
        )),
    }
}

pub(super) async fn file_decisions_in_tx(
    tx: &mut Transaction<'_, Postgres>,
    drafts: &[DecisionDraft],
) -> Result<Vec<FileDecisionResult>> {
    for draft in drafts {
        validate_draft(draft)?;
    }
    let mut results = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let project_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM projects WHERE id=$1 AND deleted_at IS NULL)",
        )
        .bind(draft.project_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_err)?;
        if !project_exists {
            return Err(Error::ProjectNotFound(draft.project_id));
        }
        let suppressed = sqlx::query(
            "SELECT wi.id, wi.project_id, wi.question, wi.decision_kind,
                        wi.answer_state, wi.created_at, wi.updated_at
                 FROM work_items wi
                 WHERE wi.project_id=$1 AND wi.kind='decision'
                   AND wi.decision_kind='spec-conflict'
                   AND wi.decision_kind=$2 AND wi.dedupe_key=$3
                   AND wi.answer_state='answered'
                   AND EXISTS (
                     SELECT 1 FROM decision_answer_events event
                     WHERE event.project_id=wi.project_id AND event.decision_id=wi.id
                       AND event.action='\"none\"'::jsonb
                   )
                 ORDER BY wi.answered_at DESC, wi.seq DESC LIMIT 1",
        )
        .bind(draft.project_id)
        .bind(&draft.kind)
        .bind(&draft.dedupe_key)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_err)?;
        if let Some(row) = suppressed {
            results.push(FileDecisionResult {
                decision: map_decision(&row)?,
                created: false,
            });
            continue;
        }
        let stage = sqlx::query(
            "SELECT auto_start FROM board_stages WHERE id=$1 AND project_id=$2 FOR UPDATE",
        )
        .bind(draft.board_stage_id)
        .bind(draft.project_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_err)?
        .ok_or(Error::BoardStageNotFound(draft.board_stage_id))?;
        if stage.try_get::<bool, _>("auto_start").map_err(db_err)? {
            return Err(Error::Conflict(
                "decisions cannot be filed into an auto-start stage".into(),
            ));
        }
        validate_work_item_refs(tx, draft.project_id, &draft.affected_work_item_ids).await?;
        let mut item_ids = super::lock_item_ids(tx, draft.board_stage_id).await?;
        let position = item_ids.len() as i32;
        let row = sqlx::query(
                "INSERT INTO work_items
             (id, project_id, board_stage_id, title, kind, position, decision_kind,
              question, options, default_applied, blocking, audience, answer_state,
              dedupe_key, previous_decision_id, created_at, updated_at)
             VALUES ($1, $2, $3, $4, 'decision', $11, $5, $4, $6, $7, $8, $9,
                     'open', $10,
                     (SELECT id FROM work_items
                      WHERE project_id=$2 AND decision_kind=$5 AND dedupe_key=$10
                        AND kind='decision' AND answer_state='answered'
                      ORDER BY answered_at DESC, seq DESC LIMIT 1), now(), now())
            ON CONFLICT (project_id, decision_kind, dedupe_key)
               WHERE kind='decision' AND answer_state='open'
             DO UPDATE SET dedupe_key=EXCLUDED.dedupe_key
             RETURNING id, project_id, question, decision_kind, answer_state, created_at, updated_at,
                       (xmax=0) AS created",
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
            .bind(position)
            .fetch_optional(&mut **tx)
            .await
            .map_err(super::constraint_err)?
            .ok_or(Error::ProjectNotFound(draft.project_id))?;
        let mut decision = map_decision(&row)?;
        let created: bool = row.try_get("created").map_err(db_err)?;
        let repeated_evidence: bool = sqlx::query_scalar(
            "SELECT COALESCE((
                   SELECT attempt_id IS NOT DISTINCT FROM $2 AND evidence=$3
                   FROM decision_evidence
                   WHERE decision_id=$1
                   ORDER BY seq DESC LIMIT 1
                 ), false)",
        )
        .bind(decision.id)
        .bind((!draft.attempt_id.is_nil()).then_some(draft.attempt_id))
        .bind(Json(&draft.evidence))
        .fetch_one(&mut **tx)
        .await
        .map_err(db_err)?;
        if !repeated_evidence {
            sqlx::query(
                    "INSERT INTO decision_evidence (project_id, decision_id, attempt_id, evidence, created_at)
                 VALUES ($1, $2, $3, $4, now())",
                )
                .bind(draft.project_id)
                .bind(decision.id)
                .bind((!draft.attempt_id.is_nil()).then_some(draft.attempt_id))
                .bind(Json(&draft.evidence))
                .execute(&mut **tx)
                .await
                .map_err(super::constraint_err)?;
            let updated_row = sqlx::query(
                "UPDATE work_items SET updated_at=now() WHERE id=$1
                     RETURNING id, project_id, question, decision_kind, answer_state,
                               created_at, updated_at",
            )
            .bind(decision.id)
            .fetch_one(&mut **tx)
            .await
            .map_err(db_err)?;
            decision = map_decision(&updated_row)?;
        }
        for affected_id in &draft.affected_work_item_ids {
            sqlx::query(
                    "INSERT INTO decision_affected_work_items (project_id, decision_id, affected_work_item_id)
                 VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
                )
                .bind(draft.project_id)
                .bind(decision.id)
                .bind(affected_id)
                .execute(&mut **tx)
                .await
                .map_err(super::constraint_err)?;
        }
        if created {
            item_ids.push(decision.id);
            super::renumber_items(tx, &item_ids).await?;
        }
        results.push(FileDecisionResult { decision, created });
    }
    Ok(results)
}

fn validate_draft(draft: &DecisionDraft) -> Result<()> {
    if !matches!(
        draft.kind.as_str(),
        "direction"
            | "wording-drift"
            | "default-applied"
            | "spec-mismatch"
            | "spec-conflict"
            | "customer-question"
            | "data-gap"
    ) {
        return Err(Error::InvalidRequest("unsupported decision kind".into()));
    }
    if !matches!(draft.audience.as_str(), "member" | "customer" | "operator") {
        return Err(Error::InvalidRequest(
            "unsupported decision audience".into(),
        ));
    }
    if !matches!(
        draft.blocking.as_str(),
        "blocks-work" | "blocks-release" | "informational"
    ) {
        return Err(Error::InvalidRequest(
            "unsupported decision blocking level".into(),
        ));
    }
    if draft.question.trim().is_empty()
        || draft.question.len() > 4_000
        || draft.dedupe_key.trim().is_empty()
        || draft.dedupe_key.len() > 100
        || draft.blocking.trim().is_empty()
    {
        return Err(Error::InvalidRequest(
            "decision question, subject, and blocking level are required".into(),
        ));
    }
    let subject_prefix = ["scenario", "discovery", "question"]
        .into_iter()
        .map(|subject| format!("{subject}:{}:", draft.kind))
        .any(|prefix| {
            draft
                .dedupe_key
                .strip_prefix(&prefix)
                .is_some_and(|digest| {
                    digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
        });
    if !subject_prefix {
        return Err(Error::InvalidRequest(
            "decision subject key must include its kind and SHA-256 digest".into(),
        ));
    }
    let options: Vec<DecisionOption> =
        serde_json::from_value(serde_json::Value::Array(draft.options.clone()))
            .map_err(|_| Error::InvalidRequest("invalid decision options".into()))?;
    let option_values: std::collections::HashSet<_> =
        options.iter().map(|option| option.value.trim()).collect();
    if options.iter().any(|option| {
        option.value.trim().is_empty()
            || option.value.len() > 200
            || option.label.trim().is_empty()
            || option.label.len() > 500
    }) || option_values.len() != options.len()
        || (draft.kind == "direction" && options.is_empty())
        || (draft.kind == "default-applied" && draft.default_applied.is_none())
        || draft.default_applied.as_ref().is_some_and(|value| {
            value.trim().is_empty()
                || value.len() > 200
                || !options.iter().any(|option| option.value == *value)
        })
    {
        return Err(Error::InvalidRequest(
            "invalid decision options or default".into(),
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
    let distinct_ids: std::collections::HashSet<_> = item_ids.iter().collect();
    if distinct_ids.len() != item_ids.len() {
        return Err(Error::InvalidRequest(
            "resulting work items must belong to the decision project and be unique".into(),
        ));
    }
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

async fn validate_produced_references(
    tx: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    decision_id: Uuid,
    references: &[DecisionProducedReference],
) -> Result<()> {
    if references.len() > MAX_RESULTING_WORK_ITEMS {
        return Err(Error::InvalidRequest(format!(
            "produced references support at most {MAX_RESULTING_WORK_ITEMS} items"
        )));
    }
    if references
        .iter()
        .cloned()
        .collect::<std::collections::HashSet<_>>()
        .len()
        != references.len()
    {
        return Err(Error::InvalidRequest(
            "produced references must be unique".into(),
        ));
    }
    if references
        .iter()
        .any(|reference| !matches!(reference, DecisionProducedReference::DiscoveryEntity { .. }))
    {
        return Err(Error::InvalidRequest(
            "answer references may only include discovery outputs".into(),
        ));
    }
    let board_item_ids = references
        .iter()
        .filter_map(|reference| match reference {
            DecisionProducedReference::BoardItem { id } => Some(*id),
            _ => None,
        })
        .collect::<Vec<_>>();
    if board_item_ids.contains(&decision_id) {
        return Err(Error::InvalidRequest(
            "a decision cannot reference itself as resulting work".into(),
        ));
    }
    validate_work_item_refs(tx, project_id, &board_item_ids).await?;
    for reference in references {
        let valid = if let DecisionProducedReference::DiscoveryEntity { kind, id } = reference {
            let query = match kind {
                DiscoveryEntityKind::Persona => "SELECT EXISTS(SELECT 1 FROM personas pe JOIN projects p ON p.org_id=pe.org_id WHERE p.id=$1 AND pe.id=$2)",
                DiscoveryEntityKind::Story => "SELECT EXISTS(SELECT 1 FROM user_stories WHERE project_id=$1 AND id=$2)",
                DiscoveryEntityKind::Job => "SELECT EXISTS(SELECT 1 FROM jobs WHERE project_id=$1 AND id=$2)",
            };
            sqlx::query_scalar::<_, bool>(query)
                .bind(project_id)
                .bind(id)
                .fetch_one(&mut **tx)
                .await
                .map_err(db_err)?
        } else {
            true
        };
        if !valid {
            return Err(Error::InvalidRequest(
                "produced references must belong to the decision project".into(),
            ));
        }
    }
    Ok(())
}

async fn answer_outputs_match(
    tx: &mut Transaction<'_, Postgres>,
    event: &DecisionAnswerEvent,
    command: &DecisionAnswerCommand,
) -> Result<bool> {
    if !command.discovery_operations.is_empty() {
        let expected = serde_json::Value::Array(
            command
                .discovery_operations
                .iter()
                .map(crate::domain::DiscoveryBatchOperation::normalized_input)
                .collect(),
        );
        if event.normalized_input.get("discovery_operations") != Some(&expected) {
            return Ok(false);
        }
    }
    let board_item_ids = event
        .produced
        .iter()
        .filter_map(|reference| match reference {
            DecisionProducedReference::BoardItem { id } => Some(*id),
            _ => None,
        })
        .collect::<Vec<_>>();
    let discovery_references = event
        .produced
        .iter()
        .filter(|reference| matches!(reference, DecisionProducedReference::DiscoveryEntity { .. }))
        .cloned()
        .collect::<Vec<_>>();
    if board_item_ids.len() != command.work_items.len()
        || (!command.discovery_operations.is_empty() && discovery_references.is_empty())
        || (command.discovery_operations.is_empty()
            && discovery_references != command.discovery_references)
        || (command.work_items.is_empty()
            && command.discovery_references.is_empty()
            && command.discovery_operations.is_empty())
            != (event.produced == [DecisionProducedReference::NoAction])
    {
        return Ok(false);
    }

    for (id, draft) in board_item_ids.iter().zip(&command.work_items) {
        let stored = sqlx::query_as::<_, (String, String)>(
            "SELECT title, description FROM work_items WHERE project_id=$1 AND id=$2",
        )
        .bind(event.project_id)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_err)?;
        let Some((title, description)) = stored else {
            return Ok(false);
        };
        let expected_description = format!(
            "{}\n\nSource decision: {}\nAnswer event: {}",
            draft.description.trim(),
            event.decision_id,
            event.id
        );
        if title != draft.title.trim() || description != expected_description {
            return Ok(false);
        }
    }
    Ok(true)
}

fn validate_answer_command(command: &DecisionAnswerCommand) -> Result<()> {
    if command.work_items.len()
        + command.discovery_references.len()
        + command.discovery_operations.len()
        > MAX_RESULTING_WORK_ITEMS
    {
        return Err(Error::InvalidRequest(format!(
            "produced references support at most {MAX_RESULTING_WORK_ITEMS} items"
        )));
    }
    if command
        .work_items
        .iter()
        .any(|draft| draft.title.trim().is_empty())
    {
        return Err(Error::InvalidRequest(
            "output work item titles must not be empty".into(),
        ));
    }
    let has_output = !command.work_items.is_empty()
        || !command.discovery_references.is_empty()
        || !command.discovery_operations.is_empty();
    if (command.action == DecisionAnswerAction::None) == has_output {
        return Err(Error::InvalidRequest(
            "none action requires no outputs, and other actions require an output".into(),
        ));
    }
    Ok(())
}

fn validate_discovery_operation_scope(
    operations: &[crate::store::DiscoveryBatchOperation],
    org_id: Uuid,
    project_id: Uuid,
) -> Result<()> {
    use crate::store::DiscoveryBatchOperation as Operation;
    let belongs_to_scope = operations.iter().all(|operation| match operation {
        Operation::CreatePersona(persona) => persona.org_id == org_id,
        Operation::UpdatePersona { org_id: target, .. }
        | Operation::ArchivePersona { org_id: target, .. } => *target == org_id,
        Operation::AttachPersona {
            project_id: target, ..
        }
        | Operation::DetachPersona {
            project_id: target, ..
        }
        | Operation::CreateStory {
            project_id: target, ..
        }
        | Operation::UpdateStory {
            project_id: target, ..
        }
        | Operation::ArchiveStory {
            project_id: target, ..
        }
        | Operation::CreateJob {
            project_id: target, ..
        }
        | Operation::UpdateJob {
            project_id: target, ..
        }
        | Operation::ArchiveJob {
            project_id: target, ..
        } => *target == project_id,
    });
    if !belongs_to_scope {
        return Err(Error::InvalidRequest(
            "discovery operations must belong to the decision organization and project".into(),
        ));
    }
    Ok(())
}

fn validate_action_produced(
    action: DecisionAnswerAction,
    produced: &[DecisionProducedReference],
) -> Result<()> {
    let is_no_action = produced == [DecisionProducedReference::NoAction];
    if (action == DecisionAnswerAction::None) != is_no_action
        || produced.is_empty()
        || (produced.len() > 1 && produced.contains(&DecisionProducedReference::NoAction))
    {
        return Err(Error::InvalidRequest(
            "none action requires exactly one no_action result".into(),
        ));
    }
    Ok(())
}

async fn insert_answer_work_items(
    tx: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    decision_id: Uuid,
    event_id: Uuid,
    drafts: &[crate::domain::DecisionWorkItemDraft],
) -> Result<Vec<DecisionProducedReference>> {
    if drafts.is_empty() {
        return Ok(Vec::new());
    }
    let stage_id = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM board_stages WHERE project_id=$1 AND auto_start=false
         ORDER BY position, id LIMIT 1 FOR UPDATE",
    )
    .bind(project_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?
    .ok_or_else(|| Error::Conflict("project has no non-auto-start board stage".into()))?;
    let mut ids = super::lock_item_ids(tx, stage_id).await?;
    let mut references = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let id = Uuid::new_v4();
        let description = format!(
            "{}\n\nSource decision: {decision_id}\nAnswer event: {event_id}",
            draft.description.trim()
        );
        sqlx::query(
            "INSERT INTO work_items
             (id, project_id, board_stage_id, title, description, priority, labels,
              position, retry_count, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, '{}', $7, 0, now(), now())",
        )
        .bind(id)
        .bind(project_id)
        .bind(stage_id)
        .bind(draft.title.trim())
        .bind(description)
        .bind(Priority::Normal.as_str())
        .bind(ids.len() as i32)
        .execute(&mut **tx)
        .await
        .map_err(super::constraint_err)?;
        ids.push(id);
        references.push(DecisionProducedReference::BoardItem { id });
    }
    super::renumber_items(tx, &ids).await?;
    Ok(references)
}

async fn append_answer(
    tx: &mut Transaction<'_, Postgres>,
    event: NewAnswerEvent<'_>,
) -> Result<DecisionAnswerEvent> {
    let row = sqlx::query(
        "INSERT INTO decision_answer_events
         (id, org_id, project_id, decision_id, subject, answer, action,
          normalized_input, produced, actor_context, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, now())
         RETURNING id, org_id, project_id, decision_id, subject, answer,
                   action, normalized_input, produced, actor_context, created_at",
    )
    .bind(event.event_id)
    .bind(event.org_id)
    .bind(event.project_id)
    .bind(event.decision_id)
    .bind(event.subject)
    .bind(&event.command.answer)
    .bind(Json(event.command.action))
    .bind(Json(event.command.normalized_input.clone()))
    .bind(Json(event.produced))
    .bind(event.command.actor_context.as_ref().map(Json))
    .fetch_one(&mut **tx)
    .await
    .map_err(super::constraint_err)?;
    let supersedes = event.supersedes;
    let mut answer_event = map_event(&row)?;
    answer_event.supersedes = supersedes;
    Ok(answer_event)
}

async fn latest_answer_reference(
    tx: &mut Transaction<'_, Postgres>,
    previous_decision_id: Option<Uuid>,
) -> Result<Option<crate::domain::DecisionAnswerSupersedes>> {
    let Some(previous_decision_id) = previous_decision_id else {
        return Ok(None);
    };
    let row = sqlx::query(
        "SELECT id, org_id, project_id, decision_id, subject, answer,
                action, normalized_input, produced, actor_context, created_at
         FROM decision_answer_events WHERE decision_id=$1 ORDER BY seq DESC LIMIT 1",
    )
    .bind(previous_decision_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    row.map(|row| {
        let event = map_event(&row)?;
        Ok(crate::domain::DecisionAnswerSupersedes {
            event_id: event.id,
            produced: event.produced,
        })
    })
    .transpose()
}

async fn set_answer(
    tx: &mut Transaction<'_, Postgres>,
    decision_id: Uuid,
    project_id: Uuid,
    subject: &str,
    answer: &str,
) -> Result<()> {
    sqlx::query(
        "UPDATE work_items SET answer_state='answered', answer=$1, answered_by=$2,
         answered_at=now(), updated_at=now() WHERE id=$3 AND project_id=$4",
    )
    .bind(answer)
    .bind(subject)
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
    let action: Json<DecisionAnswerAction> = row
        .try_get::<Option<Json<DecisionAnswerAction>>, _>("action")
        .map_err(db_err)?
        .ok_or_else(|| {
            Error::Store(
                "legacy decision answer event is missing action; use a fresh database".into(),
            )
        })?;
    let produced: Json<Vec<DecisionProducedReference>> = row
        .try_get::<Option<Json<Vec<DecisionProducedReference>>>, _>("produced")
        .map_err(db_err)?
        .ok_or_else(|| {
            Error::Store(
                "legacy decision answer event is missing produced outputs; use a fresh database"
                    .into(),
            )
        })?;
    let normalized_input: Json<serde_json::Value> = row
        .try_get::<Option<Json<serde_json::Value>>, _>("normalized_input")
        .map_err(db_err)?
        .ok_or_else(|| {
            Error::Store(
                "legacy decision answer event is missing normalized input; use a fresh database"
                    .into(),
            )
        })?;
    let actor_context = row
        .try_get::<Option<Json<crate::domain::DecisionAnswerActorContext>>, _>("actor_context")
        .map_err(db_err)?
        .map(|value| value.0);
    Ok(DecisionAnswerEvent {
        id: row.try_get("id").map_err(db_err)?,
        org_id: row.try_get("org_id").map_err(db_err)?,
        project_id: row.try_get("project_id").map_err(db_err)?,
        decision_id: row.try_get("decision_id").map_err(db_err)?,
        subject: row.try_get("subject").map_err(db_err)?,
        actor_context,
        answer: row.try_get("answer").map_err(db_err)?,
        action: action.0,
        normalized_input: normalized_input.0,
        produced: produced.0,
        supersedes: None,
        created_at: row.try_get("created_at").map_err(db_err)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{BoardStore, Store};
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
        foreign_project: Uuid,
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
            foreign_project,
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
            options: vec![
                serde_json::json!({"value": "label-a", "label": "Label A"}),
                serde_json::json!({"value": "label-b", "label": "Label B"}),
            ],
            default_applied: None,
            blocking: "blocks-work".into(),
            audience: "member".into(),
            dedupe_key: crate::domain::decision_dedupe_key(
                crate::domain::DecisionKind::WordingDrift,
                Some(dedupe_key),
                None,
                "",
            ),
            affected_work_item_ids: Vec::new(),
            created_at: Utc::now(),
        }
    }

    fn gate_draft(fixture: &Fixture) -> DecisionDraft {
        let question = "Proceed with generation?";
        DecisionDraft {
            id: Uuid::new_v4(),
            project_id: fixture.project,
            board_stage_id: fixture.stage,
            question: question.into(),
            kind: "direction".into(),
            evidence: serde_json::json!({"gate": "spec"}),
            attempt_id: fixture.attempt,
            options: vec![
                serde_json::json!({"value": "proceed", "label": "Proceed"}),
                serde_json::json!({"value": "stop", "label": "Stop"}),
            ],
            default_applied: None,
            blocking: "blocks-work".into(),
            audience: "member".into(),
            dedupe_key: crate::domain::decision_dedupe_key(
                crate::domain::DecisionKind::Direction,
                None,
                None,
                question,
            ),
            affected_work_item_ids: Vec::new(),
            created_at: Utc::now(),
        }
    }

    async fn assert_foreign_scope_rejected(
        fixture: &Fixture,
        dedupe_key: &str,
        operations: Vec<crate::domain::DiscoveryBatchOperation>,
    ) {
        let decision = fixture
            .store
            .file_decision(&draft(fixture, dedupe_key))
            .await
            .unwrap();
        let command = crate::domain::DecisionAnswerCommand::discovery("Apply this", operations);
        let error = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.decision.id,
                &command,
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::InvalidRequest(_)), "{error:?}");
        let history = fixture
            .store
            .decision_history(fixture.org, &fixture.subject, decision.decision.id)
            .await
            .unwrap();
        assert_eq!(history.decision.answer_state, "open");
        assert!(history.events.is_empty());
    }

    #[tokio::test]
    async fn gate_open_and_answer_are_atomic_and_single_use() {
        let fixture = fixture().await;
        sqlx::query("UPDATE attempts SET stage='specifying' WHERE id=$1")
            .bind(fixture.attempt)
            .execute(&fixture.store.pool)
            .await
            .unwrap();
        let draft = gate_draft(&fixture);
        let decision = fixture
            .store
            .open_gate_decision(
                &draft,
                crate::domain::WorkflowGate::Spec,
                crate::domain::Stage::AwaitingSpec,
                crate::domain::GateCheckpoint {
                    resume_stage: crate::domain::Stage::Generating,
                    deployment: None,
                    spec_snapshot: None,
                },
            )
            .await
            .unwrap()
            .decision;

        let waiting_store = PostgresStore::connect(fixture._db.url()).await.unwrap();
        let waiting = waiting_store
            .get_attempt(fixture.attempt)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(waiting.stage, crate::domain::Stage::AwaitingSpec);
        assert_eq!(waiting.gate_decision_id, Some(decision.id));
        let linked_gate: String =
            sqlx::query_scalar("SELECT gate FROM attempt_gate_decisions WHERE decision_id=$1")
                .bind(decision.id)
                .fetch_one(waiting_store.pool())
                .await
                .unwrap();
        assert_eq!(linked_gate, "spec");
        let inbox = waiting_store
            .decision_inbox(fixture.org, &fixture.subject, false)
            .await
            .unwrap();
        let gate = inbox.groups[0].decisions[0].gate.as_ref().unwrap();
        assert_eq!(gate.name, crate::domain::WorkflowGate::Spec);
        assert_eq!(gate.attempt_id, fixture.attempt);
        assert_eq!(gate.attempt_stage.as_deref(), Some("awaiting_spec"));
        let history = waiting_store
            .decision_history(fixture.org, &fixture.subject, decision.id)
            .await
            .unwrap();
        assert_eq!(
            history
                .decision
                .gate
                .as_ref()
                .unwrap()
                .attempt_stage
                .as_deref(),
            Some("awaiting_spec")
        );

        let invalid = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("approved"),
                Utc::now(),
            )
            .await;
        assert!(matches!(invalid, Err(Error::InvalidRequest(_))));
        let waiting = fixture
            .store
            .get_attempt(fixture.attempt)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(waiting.stage, crate::domain::Stage::AwaitingSpec);
        assert_eq!(waiting.gate_decision_id, Some(decision.id));

        let answered = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("proceed"),
                Utc::now(),
            )
            .await
            .unwrap();
        assert_eq!(
            answered.event.produced,
            vec![crate::domain::DecisionProducedReference::NoAction]
        );
        let resumed = fixture
            .store
            .get_attempt(fixture.attempt)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(resumed.stage, crate::domain::Stage::Queued);
        assert_eq!(resumed.gate_decision_id, None);
        let claimed = fixture.store.claim_next_attempt().await.unwrap().unwrap();
        assert_eq!(claimed.stage, crate::domain::Stage::Generating);
        assert!(claimed
            .logs
            .iter()
            .any(|line| line.message == "resumed after spec gate"));
        let duplicate_answer = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("stop"),
                Utc::now(),
            )
            .await;
        assert!(matches!(duplicate_answer, Err(Error::Conflict(_))));
        let reconnected = PostgresStore::connect(fixture._db.url()).await.unwrap();
        assert_eq!(
            reconnected
                .get_attempt(fixture.attempt)
                .await
                .unwrap()
                .unwrap()
                .stage,
            crate::domain::Stage::Generating
        );
    }

    #[tokio::test]
    async fn staged_gate_resume_claims_deploying_stage() {
        let fixture = fixture().await;
        sqlx::query("UPDATE attempts SET stage='specifying' WHERE id=$1")
            .bind(fixture.attempt)
            .execute(&fixture.store.pool)
            .await
            .unwrap();
        let mut draft = gate_draft(&fixture);
        draft.blocking = "blocks-release".into();
        let decision = fixture
            .store
            .open_gate_decision(
                &draft,
                crate::domain::WorkflowGate::Preview,
                crate::domain::Stage::AwaitingPreview,
                crate::domain::GateCheckpoint {
                    resume_stage: crate::domain::Stage::AwaitingPreview,
                    deployment: Some(crate::domain::Deployment {
                        url: "https://example.test/".into(),
                        target: "/tmp/release".into(),
                        adapter: "fake".into(),
                        candidate: None,
                    }),
                    spec_snapshot: None,
                },
            )
            .await
            .unwrap();
        fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("proceed"),
                Utc::now(),
            )
            .await
            .unwrap();

        let claimed = fixture.store.claim_next_attempt().await.unwrap().unwrap();
        assert_eq!(claimed.stage, crate::domain::Stage::Deploying);
        assert!(claimed
            .logs
            .iter()
            .any(|line| line.message == "resumed after preview gate"));
        assert_eq!(
            claimed.gate_checkpoint.unwrap().deployment.unwrap().target,
            "/tmp/release"
        );
    }

    #[tokio::test]
    async fn agent_direction_decision_does_not_block_gate_with_same_question() {
        let fixture = fixture().await;
        sqlx::query("UPDATE attempts SET stage='specifying' WHERE id=$1")
            .bind(fixture.attempt)
            .execute(&fixture.store.pool)
            .await
            .unwrap();
        let agent_decision = gate_draft(&fixture);
        fixture.store.file_decision(&agent_decision).await.unwrap();

        let affected = fixture
            .store
            .create_work_item(crate::domain::WorkItem {
                id: Uuid::new_v4(),
                project_id: fixture.project,
                board_stage_id: fixture.stage,
                title: "Affected work".into(),
                description: String::new(),
                priority: crate::domain::Priority::Normal,
                labels: vec![],
                assignee: None,
                position: 0,
                retry_count: 0,
                decision: None,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            })
            .await
            .unwrap();
        let mut gate_draft = gate_draft(&fixture);
        gate_draft.affected_work_item_ids.push(affected.id);
        let gate = fixture
            .store
            .open_gate_decision(
                &gate_draft,
                crate::domain::WorkflowGate::Spec,
                crate::domain::Stage::AwaitingSpec,
                crate::domain::GateCheckpoint {
                    resume_stage: crate::domain::Stage::Generating,
                    deployment: None,
                    spec_snapshot: None,
                },
            )
            .await
            .unwrap();
        assert_ne!(gate.decision.id, agent_decision.id);
        let dedupe_keys: Vec<String> =
            sqlx::query_scalar("SELECT dedupe_key FROM work_items WHERE id = ANY($1)")
                .bind(vec![agent_decision.id, gate.decision.id])
                .fetch_all(&fixture.store.pool)
                .await
                .unwrap();
        assert_eq!(dedupe_keys.len(), 2);
        assert_ne!(dedupe_keys[0], dedupe_keys[1]);
        let linked_affected: Uuid = sqlx::query_scalar(
            "SELECT affected_work_item_id FROM decision_affected_work_items WHERE decision_id=$1",
        )
        .bind(gate.decision.id)
        .fetch_one(&fixture.store.pool)
        .await
        .unwrap();
        assert_eq!(linked_affected, affected.id);
    }

    #[tokio::test]
    async fn stopping_gate_keeps_decision_link_and_clears_checkpoint() {
        let fixture = fixture().await;
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO model_reservations
             (attempt_id, org_id, project_id, month, reserved_tokens, remaining_tokens, created_at, updated_at)
             VALUES ($1, $2, $3, $4, 25, 25, $5, $5)",
        )
        .bind(fixture.attempt)
        .bind(fixture.org)
        .bind(fixture.project)
        .bind(crate::domain::model_usage_month(now))
        .bind(now)
        .execute(&fixture.store.pool)
        .await
        .unwrap();
        sqlx::query("UPDATE attempts SET stage='specifying' WHERE id=$1")
            .bind(fixture.attempt)
            .execute(&fixture.store.pool)
            .await
            .unwrap();
        let decision = fixture
            .store
            .open_gate_decision(
                &gate_draft(&fixture),
                crate::domain::WorkflowGate::Spec,
                crate::domain::Stage::AwaitingSpec,
                crate::domain::GateCheckpoint {
                    resume_stage: crate::domain::Stage::Generating,
                    deployment: None,
                    spec_snapshot: None,
                },
            )
            .await
            .unwrap()
            .decision;

        fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("stop"),
                Utc::now(),
            )
            .await
            .unwrap();
        let stopped = fixture
            .store
            .get_attempt(fixture.attempt)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stopped.stage, crate::domain::Stage::Failed);
        assert_eq!(stopped.gate_decision_id, Some(decision.id));
        assert!(stopped.gate_checkpoint.is_none());
        assert!(stopped.logs.last().unwrap().at.to_rfc3339().contains('T'));
        let reservation = fixture
            .store
            .get_model_reservation(fixture.attempt)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reservation.remaining_tokens, 0);
        assert!(reservation.released_at.is_some());
    }

    #[tokio::test]
    async fn operator_review_requires_admin_or_owner() {
        let fixture = fixture().await;
        sqlx::query("UPDATE attempts SET stage='specifying' WHERE id=$1")
            .bind(fixture.attempt)
            .execute(&fixture.store.pool)
            .await
            .unwrap();
        let mut draft = gate_draft(&fixture);
        draft.audience = "operator".into();
        draft.blocking = "blocks-release".into();
        let decision = fixture
            .store
            .open_gate_decision(
                &draft,
                crate::domain::WorkflowGate::OperatorReview,
                crate::domain::Stage::AwaitingOperatorReview,
                crate::domain::GateCheckpoint {
                    resume_stage: crate::domain::Stage::Building,
                    deployment: None,
                    spec_snapshot: None,
                },
            )
            .await
            .unwrap()
            .decision;

        let denied = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("proceed"),
                Utc::now(),
            )
            .await;
        assert!(matches!(denied, Err(Error::Forbidden(_))));

        sqlx::query("UPDATE memberships SET role='admin' WHERE org_id=$1 AND subject=$2")
            .bind(fixture.org)
            .bind(&fixture.subject)
            .execute(&fixture.store.pool)
            .await
            .unwrap();
        fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("proceed"),
                Utc::now(),
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn gate_answer_closes_decision_when_attempt_is_already_terminal() {
        let fixture = fixture().await;
        sqlx::query("UPDATE attempts SET stage='specifying' WHERE id=$1")
            .bind(fixture.attempt)
            .execute(&fixture.store.pool)
            .await
            .unwrap();
        let draft = gate_draft(&fixture);
        let decision = fixture
            .store
            .open_gate_decision(
                &draft,
                crate::domain::WorkflowGate::Spec,
                crate::domain::Stage::AwaitingSpec,
                crate::domain::GateCheckpoint {
                    resume_stage: crate::domain::Stage::Generating,
                    deployment: None,
                    spec_snapshot: None,
                },
            )
            .await
            .unwrap()
            .decision;
        sqlx::query("UPDATE attempts SET stage='failed' WHERE id=$1")
            .bind(fixture.attempt)
            .execute(&fixture.store.pool)
            .await
            .unwrap();

        fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("proceed"),
                Utc::now(),
            )
            .await
            .unwrap();
        let decision_state: String =
            sqlx::query_scalar("SELECT answer_state FROM work_items WHERE id=$1")
                .bind(decision.id)
                .fetch_one(&fixture.store.pool)
                .await
                .unwrap();
        assert_eq!(decision_state, "answered");
        let events: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM decision_answer_events WHERE decision_id=$1")
                .bind(decision.id)
                .fetch_one(&fixture.store.pool)
                .await
                .unwrap();
        assert_eq!(events, 1);
        let unchanged = fixture
            .store
            .get_attempt(fixture.attempt)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(unchanged.stage, crate::domain::Stage::Failed);
    }

    #[tokio::test]
    async fn customer_decision_values_are_canonical_and_validated() {
        let fixture = fixture().await;
        let mut customer = draft(&fixture, "scenario:customer-question");
        customer.kind = "customer-question".into();
        customer.audience = "customer".into();
        customer.dedupe_key = crate::domain::decision_dedupe_key(
            crate::domain::DecisionKind::CustomerQuestion,
            Some("customer-question"),
            None,
            "",
        );
        validate_draft(&customer).unwrap();
        let mut invalid_kind = customer.clone();
        invalid_kind.kind = "not-a-kind".into();
        assert!(matches!(
            validate_draft(&invalid_kind),
            Err(Error::InvalidRequest(_))
        ));
        let mut legacy_audience = customer;
        legacy_audience.audience = "end-customer".into();
        assert!(matches!(
            validate_draft(&legacy_audience),
            Err(Error::InvalidRequest(_))
        ));
    }

    #[tokio::test]
    async fn filing_deduplicates_and_answer_history_survives_reconnect() {
        let fixture = fixture().await;
        let affected = fixture
            .store
            .create_work_item(crate::domain::WorkItem {
                id: Uuid::new_v4(),
                project_id: fixture.project,
                board_stage_id: fixture.stage,
                title: "Affected work".into(),
                description: String::new(),
                priority: crate::domain::Priority::Normal,
                labels: vec![],
                assignee: None,
                position: 0,
                retry_count: 0,
                decision: None,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            })
            .await
            .unwrap();
        let mut decision_draft = draft(&fixture, "scenario:one");
        decision_draft.affected_work_item_ids.push(affected.id);
        let first = fixture.store.file_decision(&decision_draft).await.unwrap();
        let duplicate = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:one"))
            .await
            .unwrap();
        assert_eq!(first.decision.id, duplicate.decision.id);
        assert!(first.created);
        assert!(!duplicate.created);
        let evidence_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM decision_evidence WHERE decision_id=$1")
                .bind(first.decision.id)
                .fetch_one(&fixture.store.pool)
                .await
                .unwrap();
        assert_eq!(evidence_count, 1);
        let inbox = fixture
            .store
            .decision_inbox(fixture.org, &fixture.subject, false)
            .await
            .unwrap();
        let inbox_item = &inbox.groups[0].decisions[0];
        assert_eq!(inbox_item.source_attempt_ids, vec![fixture.attempt]);
        assert_eq!(inbox_item.affected_work_item_ids, vec![affected.id]);

        let mut answer = crate::domain::DecisionAnswerCommand::no_action("Label A");
        answer.actor_context = Some(crate::domain::DecisionAnswerActorContext {
            contact_id: Uuid::from_u128(42),
            sheet_id: Uuid::from_u128(43),
        });
        assert!(matches!(
            fixture
                .store
                .answer_decision(
                    fixture.org,
                    &fixture.subject,
                    first.decision.id,
                    &answer,
                    Utc::now(),
                )
                .await,
            Err(Error::InvalidRequest(_))
        ));
        fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                first.decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("Label A"),
                Utc::now(),
            )
            .await
            .unwrap();
        fixture.store.pool.close().await;
        let reopened = PostgresStore::connect(fixture._db.url()).await.unwrap();
        let history = reopened
            .decision_history(fixture.org, &fixture.subject, first.decision.id)
            .await
            .unwrap();
        assert_eq!(history.decision.answer_state, "answered");
        assert!(history.events[0].actor_context.is_none());
        assert_eq!(history.decision.evidence.len(), 1);
        assert!(history
            .decision
            .evidence
            .iter()
            .all(|evidence| evidence.attempt_id == Some(fixture.attempt)));
        assert_eq!(
            history.decision.affected_work_items,
            vec![DecisionAffectedWorkItem {
                id: affected.id,
                title: "Affected work".into(),
            }]
        );
        assert_eq!(history.events.len(), 1);
        assert_eq!(history.events[0].subject, fixture.subject);
        assert_eq!(
            history.events[0].produced,
            vec![crate::domain::DecisionProducedReference::NoAction]
        );
    }

    #[tokio::test]
    async fn inbox_advances_only_the_readers_cursor_and_hides_foreign_orgs() {
        let fixture = fixture().await;
        let filed = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:inbox"))
            .await
            .unwrap();
        let (first, concurrent) = tokio::join!(
            fixture
                .store
                .decision_inbox(fixture.org, &fixture.subject, true),
            fixture
                .store
                .decision_inbox(fixture.org, &fixture.subject, true),
        );
        let first = first.unwrap();
        let concurrent = concurrent.unwrap();
        assert_eq!(first.groups.len(), 1);
        assert!(first.groups[0].decisions[0].changed || concurrent.groups[0].decisions[0].changed);
        assert_eq!(first.groups[0].decisions[0].id, filed.decision.id);
        assert_eq!(first.groups[0].decisions[0].evidence.len(), 1);

        sqlx::query(
            "UPDATE decision_seen ds SET seen_updated_at=wi.updated_at
             FROM work_items wi WHERE ds.decision_id=wi.id AND ds.org_id=$1 AND ds.subject=$2",
        )
        .bind(fixture.org)
        .bind(&fixture.subject)
        .execute(&fixture.store.pool)
        .await
        .unwrap();
        let equal_timestamp = fixture
            .store
            .decision_inbox(fixture.org, &fixture.subject, false)
            .await
            .unwrap();
        assert!(!equal_timestamp.groups[0].decisions[0].changed);

        let unread = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:unread"))
            .await
            .unwrap();
        let passive_read = fixture
            .store
            .decision_inbox(fixture.org, &fixture.subject, false)
            .await
            .unwrap();
        assert!(passive_read
            .groups
            .iter()
            .flat_map(|group| &group.decisions)
            .any(|item| item.id == unread.decision.id && item.changed));
        let next_read = fixture
            .store
            .decision_inbox(fixture.org, &fixture.subject, false)
            .await
            .unwrap();
        assert!(next_read
            .groups
            .iter()
            .flat_map(|group| &group.decisions)
            .any(|item| item.id == unread.decision.id && item.changed));

        sqlx::query(
            "CREATE FUNCTION reject_decision_seen_insert() RETURNS trigger
             LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'test failure'; END $$",
        )
        .execute(&fixture.store.pool)
        .await
        .unwrap();
        sqlx::query(
            "CREATE TRIGGER reject_decision_seen_insert BEFORE INSERT ON decision_seen
             FOR EACH ROW EXECUTE FUNCTION reject_decision_seen_insert()",
        )
        .execute(&fixture.store.pool)
        .await
        .unwrap();
        assert!(fixture
            .store
            .decision_inbox(fixture.org, &fixture.subject, true)
            .await
            .is_err());
        sqlx::query("DROP TRIGGER reject_decision_seen_insert ON decision_seen")
            .execute(&fixture.store.pool)
            .await
            .unwrap();
        sqlx::query("DROP FUNCTION reject_decision_seen_insert()")
            .execute(&fixture.store.pool)
            .await
            .unwrap();
        let after_failed_read = fixture
            .store
            .decision_inbox(fixture.org, &fixture.subject, false)
            .await
            .unwrap();
        assert!(after_failed_read
            .groups
            .iter()
            .flat_map(|group| &group.decisions)
            .any(|item| item.id == unread.decision.id && item.changed));

        let second = fixture
            .store
            .decision_inbox(fixture.org, &fixture.subject, true)
            .await
            .unwrap();
        assert!(!second.groups[0].decisions[0].changed);

        sqlx::query(
            "INSERT INTO memberships (org_id, subject, username, role, created_at)
             VALUES ($1, 'member-2', 'member-2', 'member', now())",
        )
        .bind(fixture.org)
        .execute(&fixture.store.pool)
        .await
        .unwrap();
        let other_reader = fixture
            .store
            .decision_inbox(fixture.org, "member-2", true)
            .await
            .unwrap();
        assert!(other_reader.groups[0].decisions[0].changed);

        let error = fixture
            .store
            .decision_inbox(fixture.foreign_org, &fixture.subject, true)
            .await
            .unwrap_err();
        assert!(matches!(error, Error::OrgNotFound(id) if id == fixture.foreign_org));

        fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                filed.decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("Choose A"),
                Utc::now(),
            )
            .await
            .unwrap();
        let answered = fixture
            .store
            .decision_inbox(fixture.org, &fixture.subject, true)
            .await
            .unwrap();
        assert_eq!(answered.answered_since_last_look.len(), 1);
        assert_eq!(answered.answered_since_last_look[0].id, filed.decision.id);
        assert_eq!(
            answered.answered_since_last_look[0].answered_by,
            fixture.subject
        );
        let answered_again = fixture
            .store
            .decision_inbox(fixture.org, &fixture.subject, true)
            .await
            .unwrap();
        assert!(answered_again.answered_since_last_look.is_empty());
    }

    #[tokio::test]
    async fn batch_filing_rolls_back_when_a_later_entry_is_invalid() {
        let fixture = fixture().await;
        let first = draft(&fixture, "scenario:first");
        let mut invalid = draft(&fixture, "scenario:invalid");
        invalid.board_stage_id = Uuid::new_v4();

        assert!(fixture
            .store
            .file_decisions(&[first, invalid])
            .await
            .is_err());
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM work_items WHERE project_id=$1 AND kind='decision'",
        )
        .bind(fixture.project)
        .fetch_one(&fixture.store.pool)
        .await
        .unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn concurrent_filings_allocate_positions_under_the_stage_lock() {
        let fixture = fixture().await;
        let first = draft(&fixture, "scenario:position-one");
        let second = draft(&fixture, "scenario:position-two");
        let (first, second) = tokio::join!(
            fixture.store.file_decision(&first),
            fixture.store.file_decision(&second),
        );
        let first = first.unwrap();
        let second = second.unwrap();
        let mut positions: Vec<i32> = sqlx::query_scalar(
            "SELECT position FROM work_items WHERE id=ANY($1) ORDER BY position",
        )
        .bind(vec![first.decision.id, second.decision.id])
        .fetch_all(&fixture.store.pool)
        .await
        .unwrap();
        positions.sort_unstable();
        assert_eq!(positions, vec![0, 1]);
    }

    #[tokio::test]
    async fn answered_recurrence_links_to_previous_record_and_subjects_are_project_scoped() {
        let fixture = fixture().await;
        let mut initial = draft(&fixture, "scenario:recurs");
        initial.kind = "direction".into();
        initial.dedupe_key = crate::domain::decision_dedupe_key(
            crate::domain::DecisionKind::Direction,
            Some("scenario:recurs"),
            None,
            "",
        );
        let first = fixture.store.file_decision(&initial).await.unwrap();
        fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                first.decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("Label A"),
                Utc::now(),
            )
            .await
            .unwrap();

        let mut recurring_draft = initial.clone();
        recurring_draft.id = Uuid::new_v4();
        recurring_draft.created_at = Utc::now();
        let recurring = fixture.store.file_decision(&recurring_draft).await.unwrap();
        assert!(recurring.created);
        let previous: Uuid =
            sqlx::query_scalar("SELECT previous_decision_id FROM work_items WHERE id=$1")
                .bind(recurring.decision.id)
                .fetch_one(&fixture.store.pool)
                .await
                .unwrap();
        assert_eq!(previous, first.decision.id);
        let error = fixture
            .store
            .delete_work_item(fixture.project, first.decision.id)
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Conflict(_)), "{error:?}");

        let mut other_kind_draft = draft(&fixture, "scenario:recurs");
        other_kind_draft.kind = "spec-mismatch".into();
        other_kind_draft.dedupe_key = crate::domain::decision_dedupe_key(
            crate::domain::DecisionKind::SpecMismatch,
            Some("scenario:recurs"),
            None,
            "",
        );
        let other_kind = fixture
            .store
            .file_decision(&other_kind_draft)
            .await
            .unwrap();
        assert_ne!(other_kind.decision.id, recurring.decision.id);
        let mut duplicate_other_kind_draft = other_kind_draft.clone();
        duplicate_other_kind_draft.id = Uuid::new_v4();
        duplicate_other_kind_draft.created_at = Utc::now();
        let duplicate_other_kind = fixture
            .store
            .file_decision(&duplicate_other_kind_draft)
            .await
            .unwrap();
        assert_eq!(other_kind.decision.id, duplicate_other_kind.decision.id);

        let mut other_project = draft(&fixture, "scenario:recurs");
        other_project.project_id = fixture.foreign_project;
        other_project.board_stage_id = sqlx::query_scalar(
            "INSERT INTO board_stages (id, project_id, name, position, created_at, updated_at)
                 VALUES ($1, $2, 'Backlog', 0, now(), now()) RETURNING id",
        )
        .bind(Uuid::new_v4())
        .bind(fixture.foreign_project)
        .fetch_one(&fixture.store.pool)
        .await
        .unwrap();
        other_project.attempt_id = fixture.foreign_attempt;
        let separate = fixture.store.file_decision(&other_project).await.unwrap();
        assert_ne!(separate.decision.id, recurring.decision.id);
    }

    #[tokio::test]
    async fn decisions_keep_fields_on_board_and_cannot_enter_auto_start_stages() {
        let fixture = fixture().await;
        let filed = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:move"))
            .await
            .unwrap();
        let auto_stage = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO board_stages (id, project_id, name, position, auto_start, created_at, updated_at)
             VALUES ($1, $2, 'Automatic', 1, true, now(), now())",
        )
        .bind(auto_stage)
        .bind(fixture.project)
        .execute(&fixture.store.pool)
        .await
        .unwrap();
        let mut auto_filing = draft(&fixture, "scenario:auto-filing");
        auto_filing.board_stage_id = auto_stage;
        let error = fixture.store.file_decision(&auto_filing).await.unwrap_err();
        assert!(matches!(error, Error::Conflict(_)), "{error:?}");
        let foreign_stage: Uuid = sqlx::query_scalar(
            "INSERT INTO board_stages (id, project_id, name, position, created_at, updated_at)
             VALUES ($1, $2, 'Foreign', 0, now(), now()) RETURNING id",
        )
        .bind(Uuid::new_v4())
        .bind(fixture.foreign_project)
        .fetch_one(&fixture.store.pool)
        .await
        .unwrap();
        let mut foreign_filing = draft(&fixture, "scenario:foreign-stage");
        foreign_filing.board_stage_id = foreign_stage;
        let error = fixture
            .store
            .file_decision(&foreign_filing)
            .await
            .unwrap_err();
        assert!(matches!(error, Error::BoardStageNotFound(_)), "{error:?}");
        let error = fixture
            .store
            .move_work_item(fixture.project, filed.decision.id, auto_stage, None)
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Conflict(_)), "{error:?}");

        let moved = fixture
            .store
            .move_work_item(fixture.project, filed.decision.id, fixture.stage, None)
            .await
            .unwrap();
        assert_eq!(
            moved.decision.as_ref().unwrap().question,
            filed.decision.question
        );
        let mut edited = moved;
        edited.title = "Updated title".into();
        let edited = fixture.store.update_work_item(edited).await.unwrap();
        assert_eq!(
            edited.decision.as_ref().unwrap().options,
            draft(&fixture, "scenario:move").options
        );
        let board = fixture.store.board(fixture.project).await.unwrap();
        let card = board.stages[0]
            .items
            .iter()
            .find(|card| card.item.id == filed.decision.id)
            .unwrap();
        assert_eq!(card.item.decision.as_ref().unwrap().kind, "wording-drift");

        let mut stage = fixture.store.list_stages(fixture.project).await.unwrap()[0].clone();
        stage.auto_start = true;
        let error = fixture.store.update_stage(stage).await.unwrap_err();
        assert!(matches!(error, Error::Conflict(_)), "{error:?}");
    }

    #[tokio::test]
    async fn answer_rejects_empty_answers_and_non_member_or_answered_records() {
        let fixture = fixture().await;
        let mut end_customer = draft(&fixture, "scenario:customer");
        end_customer.audience = "customer".into();
        let end_customer = fixture.store.file_decision(&end_customer).await.unwrap();
        let mut operator = draft(&fixture, "scenario:operator");
        operator.audience = "operator".into();
        let operator = fixture.store.file_decision(&operator).await.unwrap();
        let member = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:member"))
            .await
            .unwrap();

        for id in [end_customer.decision.id, operator.decision.id] {
            let error = fixture
                .store
                .answer_decision(
                    fixture.org,
                    &fixture.subject,
                    id,
                    &crate::domain::DecisionAnswerCommand::no_action("answer"),
                    Utc::now(),
                )
                .await
                .unwrap_err();
            assert!(matches!(error, Error::Conflict(_)), "{error:?}");
        }
        let error = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                member.decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("  \n"),
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::InvalidRequest(_)), "{error:?}");
        fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                member.decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("accepted"),
                Utc::now(),
            )
            .await
            .unwrap();
        let error = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                member.decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("again"),
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Conflict(_)), "{error:?}");
    }

    #[tokio::test]
    async fn ungated_direction_decision_rejects_propagation_action() {
        let fixture = fixture().await;
        let mut direction = draft(&fixture, "scenario:ungated-direction");
        direction.kind = "direction".into();
        direction.dedupe_key = crate::domain::decision_dedupe_key(
            crate::domain::DecisionKind::Direction,
            Some("scenario:ungated-direction"),
            None,
            "",
        );
        let filed = fixture.store.file_decision(&direction).await.unwrap();
        let command = crate::domain::DecisionAnswerCommand::from_board_items(
            "proceed",
            &[crate::domain::DecisionWorkItemDraft {
                title: "Must not be inserted".into(),
                description: String::new(),
            }],
        );

        let error = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                filed.decision.id,
                &command,
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::InvalidRequest(_)), "{error:?}");
        let history = fixture
            .store
            .decision_history(fixture.org, &fixture.subject, filed.decision.id)
            .await
            .unwrap();
        assert_eq!(history.decision.answer_state, "open");
        assert!(history.events.is_empty());
    }

    #[test]
    fn answer_action_matches_exactly_one_no_action_reference() {
        use crate::domain::{DecisionAnswerAction as Action, DecisionProducedReference as Ref};

        assert!(validate_action_produced(Action::None, &[Ref::NoAction]).is_ok());
        assert!(validate_action_produced(
            Action::CodeFix,
            &[Ref::BoardItem { id: Uuid::new_v4() }]
        )
        .is_ok());
        assert!(validate_action_produced(Action::None, &[]).is_err());
        assert!(validate_action_produced(Action::CodeFix, &[]).is_err());
        assert!(
            validate_action_produced(Action::None, &[Ref::BoardItem { id: Uuid::new_v4() }])
                .is_err()
        );
        assert!(validate_action_produced(
            Action::CodeFix,
            &[Ref::NoAction, Ref::BoardItem { id: Uuid::new_v4() }]
        )
        .is_err());
    }

    #[tokio::test]
    async fn propagation_records_typed_outputs_and_returns_the_same_event_on_retry() {
        let fixture = fixture().await;
        let filed = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:propagation-retry"))
            .await
            .unwrap();
        let command = crate::domain::DecisionAnswerCommand::from_board_items(
            "apply the correction",
            &[crate::domain::DecisionWorkItemDraft {
                title: "Apply the correction".into(),
                description: "Fix the reported issue.".into(),
            }],
        );

        let first = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                filed.decision.id,
                &command,
                Utc::now(),
            )
            .await
            .unwrap();
        let retried = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                filed.decision.id,
                &command,
                Utc::now(),
            )
            .await
            .unwrap();

        let mut different_outputs = command.clone();
        different_outputs.work_items[0].title = "Different output".into();
        let error = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                filed.decision.id,
                &different_outputs,
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Conflict(_)), "{error:?}");

        assert_eq!(first.event.id, retried.event.id);
        assert_eq!(
            first.event.action,
            crate::domain::DecisionAnswerAction::CodeFix
        );
        let [crate::domain::DecisionProducedReference::BoardItem { id }] =
            first.event.produced.as_slice()
        else {
            panic!("expected one board item reference");
        };
        let item = fixture
            .store
            .work_item(fixture.project, *id)
            .await
            .unwrap()
            .unwrap()
            .item;
        assert_eq!(item.title, "Apply the correction");
        assert_eq!(item.board_stage_id, fixture.stage);
        assert!(item.description.contains(&filed.decision.id.to_string()));
        assert!(item.description.contains(&first.event.id.to_string()));
        let history = fixture
            .store
            .decision_history(fixture.org, &fixture.subject, filed.decision.id)
            .await
            .unwrap();
        assert_eq!(history.events, vec![first.event]);
    }

    #[tokio::test]
    async fn legacy_answer_event_with_null_propagation_fields_has_descriptive_error() {
        let fixture = fixture().await;
        let filed = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:legacy-answer-event"))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO decision_answer_events
             (id, org_id, project_id, decision_id, subject, answer, action,
              normalized_input, produced, created_at)
             VALUES ($1, $2, $3, $4, $5, 'legacy answer', NULL, NULL, NULL, now())",
        )
        .bind(Uuid::new_v4())
        .bind(fixture.org)
        .bind(fixture.project)
        .bind(filed.decision.id)
        .bind(&fixture.subject)
        .execute(&fixture.store.pool)
        .await
        .unwrap();

        let error = fixture
            .store
            .decision_history(fixture.org, &fixture.subject, filed.decision.id)
            .await
            .unwrap_err();
        assert!(
            matches!(error, Error::Store(ref message) if message.contains("legacy decision answer event is missing action") && message.contains("fresh database")),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn answer_write_failure_rolls_back_event_and_decision_state() {
        let fixture = fixture().await;
        let filed = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:answer-write-failure"))
            .await
            .unwrap();
        sqlx::query(
            "CREATE FUNCTION fail_answer_event_insert() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN RAISE EXCEPTION 'injected answer event failure'; END $$",
        )
        .execute(fixture.store.pool())
        .await
        .unwrap();
        sqlx::query(
            "CREATE TRIGGER fail_answer_event_insert BEFORE INSERT ON decision_answer_events
             FOR EACH ROW EXECUTE FUNCTION fail_answer_event_insert()",
        )
        .execute(fixture.store.pool())
        .await
        .unwrap();
        let command = crate::domain::DecisionAnswerCommand::from_board_items(
            "answer",
            &[crate::domain::DecisionWorkItemDraft {
                title: "Output that must roll back".into(),
                description: "Must roll back.".into(),
            }],
        );

        assert!(fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                filed.decision.id,
                &command,
                Utc::now()
            )
            .await
            .is_err());
        let history = fixture
            .store
            .decision_history(fixture.org, &fixture.subject, filed.decision.id)
            .await
            .unwrap();
        assert_eq!(history.decision.answer_state, "open");
        assert!(history.events.is_empty());
        let outputs: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM work_items WHERE project_id=$1 AND title='Output that must roll back'",
        )
        .bind(fixture.project)
        .fetch_one(&fixture.store.pool)
        .await
        .unwrap();
        assert_eq!(outputs, 0);
        let answer: Option<String> =
            sqlx::query_scalar("SELECT answer FROM work_items WHERE id=$1")
                .bind(filed.decision.id)
                .fetch_one(&fixture.store.pool)
                .await
                .unwrap();
        assert_eq!(answer, None);
    }

    #[tokio::test]
    async fn answers_enforce_text_and_result_reference_limits() {
        let fixture = fixture().await;
        let filed = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:answer-limits"))
            .await
            .unwrap();
        let oversized = (0..=MAX_RESULTING_WORK_ITEMS)
            .map(|index| crate::domain::DecisionWorkItemDraft {
                title: format!("Output {index}"),
                description: String::new(),
            })
            .collect::<Vec<_>>();
        let blank_title = [crate::domain::DecisionWorkItemDraft {
            title: "  ".into(),
            description: String::new(),
        }];
        let commands = [
            crate::domain::DecisionAnswerCommand::no_action(
                "a".repeat(MAX_DECISION_ANSWER_LENGTH + 1),
            ),
            crate::domain::DecisionAnswerCommand::from_board_items("too many outputs", &oversized),
            crate::domain::DecisionAnswerCommand::from_board_items("blank title", &blank_title),
        ];
        for command in commands {
            let error = fixture
                .store
                .answer_decision(
                    fixture.org,
                    &fixture.subject,
                    filed.decision.id,
                    &command,
                    Utc::now(),
                )
                .await
                .unwrap_err();
            assert!(matches!(error, Error::InvalidRequest(_)), "{error:?}");
        }
    }

    #[tokio::test]
    async fn bulk_answer_results_follow_request_order() {
        let fixture = fixture().await;
        let first = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:bulk-order-first"))
            .await
            .unwrap();
        let second = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:bulk-order-second"))
            .await
            .unwrap();
        let events = fixture
            .store
            .answer_decisions(
                fixture.org,
                &fixture.subject,
                &[second.decision.id, first.decision.id],
                "wording-drift",
                Utc::now(),
            )
            .await
            .unwrap();
        assert_eq!(events[0].decision_id, second.decision.id);
        assert_eq!(events[1].decision_id, first.decision.id);
    }

    #[tokio::test]
    async fn bulk_answer_reports_every_invalid_id_with_a_reason() {
        let fixture = fixture().await;
        let work = fixture
            .store
            .create_work_item(crate::domain::WorkItem {
                id: Uuid::new_v4(),
                project_id: fixture.project,
                board_stage_id: fixture.stage,
                title: "Work item".into(),
                description: String::new(),
                priority: crate::domain::Priority::Normal,
                labels: vec![],
                assignee: None,
                position: 0,
                retry_count: 0,
                decision: None,
                created_at: Utc::now(),
                updated_at: Utc::now(),
            })
            .await
            .unwrap();
        let inaccessible = Uuid::new_v4();
        let mut end_customer = draft(&fixture, "scenario:bulk-audience");
        end_customer.audience = "customer".into();
        let end_customer = fixture.store.file_decision(&end_customer).await.unwrap();
        let answered = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:bulk-answered"))
            .await
            .unwrap();
        fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                answered.decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("done"),
                Utc::now(),
            )
            .await
            .unwrap();
        let error = fixture
            .store
            .answer_decisions(
                fixture.org,
                &fixture.subject,
                &[
                    work.id,
                    inaccessible,
                    end_customer.decision.id,
                    answered.decision.id,
                ],
                "wording-drift",
                Utc::now(),
            )
            .await
            .unwrap_err();
        let Error::DecisionBulkFailures {
            failures,
            conflict: true,
        } = error
        else {
            panic!("expected structured conflict, got {error:?}");
        };
        let failures = failures
            .into_iter()
            .map(|failure| (failure.id, failure.reason))
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(failures[&work.id], "not a decision");
        assert_eq!(failures[&inaccessible], "not found");
        assert_eq!(failures[&end_customer.decision.id], "not answerable");
        assert_eq!(failures[&answered.decision.id], "already answered");
    }

    #[tokio::test]
    async fn decision_deletion_with_answer_history_is_a_conflict() {
        let fixture = fixture().await;
        let filed = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:delete"))
            .await
            .unwrap();
        fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                filed.decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("answered"),
                Utc::now(),
            )
            .await
            .unwrap();
        let error = fixture
            .store
            .delete_work_item(fixture.project, filed.decision.id)
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Conflict(_)), "{error:?}");
    }

    #[tokio::test]
    async fn answer_event_table_rejects_update_delete_and_truncate() {
        let fixture = fixture().await;
        let filed = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:append-only"))
            .await
            .unwrap();
        let event = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                filed.decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("answer"),
                Utc::now(),
            )
            .await
            .unwrap();
        assert!(
            sqlx::query("UPDATE decision_answer_events SET answer='changed' WHERE id=$1")
                .bind(event.event.id)
                .execute(&fixture.store.pool)
                .await
                .is_err()
        );
        assert!(
            sqlx::query("DELETE FROM decision_answer_events WHERE id=$1")
                .bind(event.event.id)
                .execute(&fixture.store.pool)
                .await
                .is_err()
        );
        assert!(sqlx::query("TRUNCATE decision_answer_events")
            .execute(&fixture.store.pool)
            .await
            .is_err());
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
                valid.decision.id,
                &crate::domain::DecisionAnswerCommand::no_action("Label A"),
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::WorkItemNotFound(_)), "{error:?}");
        let state: String = sqlx::query_scalar("SELECT answer_state FROM work_items WHERE id=$1")
            .bind(valid.decision.id)
            .fetch_one(&fixture.store.pool)
            .await
            .unwrap();
        assert_eq!(state, "open");

        let foreign_stage: Uuid = sqlx::query_scalar(
            "INSERT INTO board_stages (id, project_id, name, position, created_at, updated_at)
             VALUES ($1, $2, 'Backlog', 0, now(), now()) RETURNING id",
        )
        .bind(Uuid::new_v4())
        .bind(fixture.foreign_project)
        .fetch_one(&fixture.store.pool)
        .await
        .unwrap();
        let foreign_work: Uuid = sqlx::query_scalar(
            "INSERT INTO work_items (id, project_id, board_stage_id, title, position, created_at, updated_at)
             VALUES ($1, $2, $3, 'Foreign work', 0, now(), now()) RETURNING id",
        )
        .bind(Uuid::new_v4())
        .bind(fixture.foreign_project)
        .bind(foreign_stage)
        .fetch_one(&fixture.store.pool)
        .await
        .unwrap();
        let foreign_job = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO jobs (id, project_id, situation, motivation, outcome,
             created_by, updated_by, created_at, updated_at)
             VALUES ($1, $2, 'situation', 'motivation', 'outcome', 'member-2', 'member-2', now(), now())",
        )
        .bind(foreign_job)
        .bind(fixture.foreign_project)
        .execute(&fixture.store.pool)
        .await
        .unwrap();
        let mut bad_affected = draft(&fixture, "scenario:foreign-affect");
        bad_affected.affected_work_item_ids.push(foreign_work);
        let error = fixture
            .store
            .file_decision(&bad_affected)
            .await
            .unwrap_err();
        assert!(matches!(error, Error::InvalidRequest(_)), "{error:?}");

        let command = crate::domain::DecisionAnswerCommand {
            answer: "apply".into(),
            action: crate::domain::DecisionAnswerAction::DiscoveryBatch,
            normalized_input: serde_json::Value::Null,
            work_items: Vec::new(),
            discovery_references: vec![crate::domain::DecisionProducedReference::DiscoveryEntity {
                kind: crate::domain::DiscoveryEntityKind::Job,
                id: foreign_job,
            }],
            discovery_operations: Vec::new(),
            actor_context: None,
        };
        let error = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                valid.decision.id,
                &command,
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::InvalidRequest(_)), "{error:?}");
        let history = fixture
            .store
            .decision_history(fixture.org, &fixture.subject, valid.decision.id)
            .await
            .unwrap();
        assert_eq!(history.decision.answer_state, "open");
        assert!(history.events.is_empty());
    }

    #[tokio::test]
    async fn discovery_job_and_story_references_cannot_cross_projects_in_same_org() {
        let fixture = fixture().await;
        let same_org_project = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO projects
             (id, org_id, slug, name, repository_url, repository_origin, url, created_at, updated_at)
             VALUES ($1, $2, 'same-org-other-project', 'Same org other project',
                     'file:///same-org-other.git', 'managed', '/apps/test/other/', now(), now())",
        )
        .bind(same_org_project)
        .bind(fixture.org)
        .execute(&fixture.store.pool)
        .await
        .unwrap();
        let job_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO jobs (id, project_id, situation, motivation, outcome,
             created_by, updated_by, created_at, updated_at)
             VALUES ($1, $2, 'situation', 'motivation', 'outcome', $3, $3, now(), now())",
        )
        .bind(job_id)
        .bind(same_org_project)
        .bind(&fixture.subject)
        .execute(&fixture.store.pool)
        .await
        .unwrap();
        let persona_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO personas
             (id, org_id, name, role, version, origin, created_by, updated_by, created_at, updated_at)
             VALUES ($1, $2, 'Persona', 'Role', 1, 'human', $3, $3, now(), now())",
        )
        .bind(persona_id)
        .bind(fixture.org)
        .bind(&fixture.subject)
        .execute(&fixture.store.pool)
        .await
        .unwrap();
        let story_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO user_stories
             (id, project_id, persona_id, title, as_a, i_want, so_that,
              acceptance_criteria, priority, created_by, updated_by, created_at, updated_at)
             VALUES ($1, $2, $3, 'Story', 'a user', 'to act', 'to benefit',
                     '[]', 'should', $4, $4, now(), now())",
        )
        .bind(story_id)
        .bind(same_org_project)
        .bind(persona_id)
        .bind(&fixture.subject)
        .execute(&fixture.store.pool)
        .await
        .unwrap();
        let decision = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:same-org-cross-project"))
            .await
            .unwrap();

        for reference in [
            crate::domain::DecisionProducedReference::DiscoveryEntity {
                kind: crate::domain::DiscoveryEntityKind::Job,
                id: job_id,
            },
            crate::domain::DecisionProducedReference::DiscoveryEntity {
                kind: crate::domain::DiscoveryEntityKind::Story,
                id: story_id,
            },
        ] {
            let command = crate::domain::DecisionAnswerCommand {
                answer: "apply".into(),
                action: crate::domain::DecisionAnswerAction::DiscoveryBatch,
                normalized_input: serde_json::Value::Null,
                work_items: Vec::new(),
                discovery_references: vec![reference],
                discovery_operations: Vec::new(),
                actor_context: None,
            };
            let error = fixture
                .store
                .answer_decision(
                    fixture.org,
                    &fixture.subject,
                    decision.decision.id,
                    &command,
                    Utc::now(),
                )
                .await
                .unwrap_err();
            assert!(matches!(error, Error::InvalidRequest(_)), "{error:?}");
            let history = fixture
                .store
                .decision_history(fixture.org, &fixture.subject, decision.decision.id)
                .await
                .unwrap();
            assert_eq!(history.decision.answer_state, "open");
            assert!(history.events.is_empty());
        }
    }

    #[tokio::test]
    async fn discovery_persona_reference_cannot_cross_orgs() {
        let fixture = fixture().await;
        let persona_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO personas
             (id, org_id, name, role, version, origin, created_by, updated_by, created_at, updated_at)
             VALUES ($1, $2, 'Foreign persona', 'Role', 1, 'human', 'member-2', 'member-2', now(), now())",
        )
        .bind(persona_id)
        .bind(fixture.foreign_org)
        .execute(&fixture.store.pool)
        .await
        .unwrap();
        let decision = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:foreign-persona"))
            .await
            .unwrap();
        let command = crate::domain::DecisionAnswerCommand {
            answer: "apply".into(),
            action: crate::domain::DecisionAnswerAction::DiscoveryBatch,
            normalized_input: serde_json::Value::Null,
            work_items: Vec::new(),
            discovery_references: vec![crate::domain::DecisionProducedReference::DiscoveryEntity {
                kind: crate::domain::DiscoveryEntityKind::Persona,
                id: persona_id,
            }],
            discovery_operations: Vec::new(),
            actor_context: None,
        };

        let error = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.decision.id,
                &command,
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::InvalidRequest(_)), "{error:?}");
        let history = fixture
            .store
            .decision_history(fixture.org, &fixture.subject, decision.decision.id)
            .await
            .unwrap();
        assert_eq!(history.decision.answer_state, "open");
        assert!(history.events.is_empty());
    }

    #[tokio::test]
    async fn answer_rejects_story_operation_for_a_foreign_project() {
        let fixture = fixture().await;
        assert_foreign_scope_rejected(
            &fixture,
            "scenario:foreign-story-scope",
            vec![crate::domain::DiscoveryBatchOperation::CreateStory {
                project_id: fixture.foreign_project,
                content: crate::domain::UserStoryContent {
                    persona_id: Uuid::new_v4(),
                    title: "Foreign story".into(),
                    as_a: "user".into(),
                    i_want: "a story".into(),
                    so_that: "scope is checked".into(),
                    acceptance_criteria: vec![],
                    priority: crate::domain::Priority::Should,
                },
                created_by: "spoofed".into(),
            }],
        )
        .await;
    }

    #[tokio::test]
    async fn answer_rejects_job_operation_for_a_foreign_project() {
        let fixture = fixture().await;
        assert_foreign_scope_rejected(
            &fixture,
            "scenario:foreign-job-scope",
            vec![crate::domain::DiscoveryBatchOperation::CreateJob {
                project_id: fixture.foreign_project,
                content: crate::domain::JobContent {
                    persona_id: None,
                    situation: "A foreign project needs work".into(),
                    motivation: "scope is checked".into(),
                    outcome: "a rejected operation".into(),
                    workaround: None,
                },
                created_by: "spoofed".into(),
            }],
        )
        .await;
    }

    #[tokio::test]
    async fn answer_rejects_persona_operation_for_a_foreign_org() {
        let fixture = fixture().await;
        assert_foreign_scope_rejected(
            &fixture,
            "scenario:foreign-persona-scope",
            vec![crate::domain::DiscoveryBatchOperation::ArchivePersona {
                org_id: fixture.foreign_org,
                persona_id: Uuid::new_v4(),
                archived_by: "spoofed".into(),
            }],
        )
        .await;
    }

    #[tokio::test]
    async fn answer_applies_typed_discovery_batch_atomically_and_records_created_ids() {
        let fixture = fixture().await;
        let seed = fixture
            .store
            .create_persona(
                fixture.org,
                crate::domain::PersonaContent {
                    name: "Seed persona".into(),
                    role: "Supports an approved baseline".into(),
                    goals: vec![],
                    pains: vec![],
                    constraints: vec![],
                },
                &fixture.subject,
                crate::domain::Origin::Human,
            )
            .await
            .unwrap();
        fixture
            .store
            .attach_persona(fixture.project, seed.id, None)
            .await
            .unwrap();
        let (approved_before_answer, created) = fixture
            .store
            .approve_discovery_revision(fixture.project, "approver")
            .await
            .unwrap();
        assert!(created);
        let decision = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:answer-discovery"))
            .await
            .unwrap();
        let persona_id = Uuid::new_v4();
        let operations = vec![
            crate::store::DiscoveryBatchOperation::CreatePersona(crate::domain::Persona {
                id: persona_id,
                org_id: fixture.org,
                name: "Researcher".into(),
                role: "Learns quickly".into(),
                goals: vec![],
                pains: vec![],
                constraints: vec![],
                version: 1,
                origin: crate::domain::Origin::Human,
                created_by: "spoofed".into(),
                updated_by: "spoofed".into(),
                created_at: Utc::now(),
                updated_at: Utc::now(),
                archived_at: None,
            }),
            crate::store::DiscoveryBatchOperation::AttachPersona {
                project_id: fixture.project,
                persona_id,
                version: None,
            },
            crate::store::DiscoveryBatchOperation::CreateStory {
                project_id: fixture.project,
                content: crate::domain::UserStoryContent {
                    persona_id,
                    title: "Find a plan".into(),
                    as_a: "researcher".into(),
                    i_want: "a clear plan".into(),
                    so_that: "I can act".into(),
                    acceptance_criteria: vec!["plan is visible".into()],
                    priority: crate::domain::Priority::Should,
                },
                created_by: "spoofed".into(),
            },
            crate::store::DiscoveryBatchOperation::CreateJob {
                project_id: fixture.project,
                content: crate::domain::JobContent {
                    persona_id: Some(persona_id),
                    situation: "planning".into(),
                    motivation: "make progress".into(),
                    outcome: "a selected plan".into(),
                    workaround: None,
                },
                created_by: "spoofed".into(),
            },
        ];
        let command = crate::domain::DecisionAnswerCommand::discovery("Product fact", operations);
        let result = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.decision.id,
                &command,
                Utc::now(),
            )
            .await
            .unwrap();
        assert_eq!(result.event.subject, fixture.subject);
        assert_eq!(result.event.produced.len(), 3);
        assert_eq!(
            result.event.produced[0],
            crate::domain::DecisionProducedReference::DiscoveryEntity {
                kind: crate::domain::DiscoveryEntityKind::Persona,
                id: persona_id,
            }
        );
        assert!(matches!(
            result.event.produced[1],
            crate::domain::DecisionProducedReference::DiscoveryEntity {
                kind: crate::domain::DiscoveryEntityKind::Story,
                ..
            }
        ));
        assert!(matches!(
            result.event.produced[2],
            crate::domain::DecisionProducedReference::DiscoveryEntity {
                kind: crate::domain::DiscoveryEntityKind::Job,
                ..
            }
        ));
        let persona = fixture
            .store
            .get_persona(fixture.org, persona_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(persona.created_by, fixture.subject);
        assert_eq!(persona.updated_by, fixture.subject);
        assert_eq!(persona.archived_at, None);
        let actors: Vec<String> = sqlx::query_scalar(
            "SELECT created_by FROM user_stories WHERE project_id=$1 UNION ALL SELECT created_by FROM jobs WHERE project_id=$1",
        )
        .bind(fixture.project)
        .fetch_all(&fixture.store.pool)
        .await
        .unwrap();
        assert_eq!(
            actors,
            vec![fixture.subject.clone(), fixture.subject.clone()]
        );
        let retry = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.decision.id,
                &command,
                Utc::now(),
            )
            .await
            .unwrap();
        assert_eq!(retry.event.id, result.event.id);
        assert_eq!(retry.event.produced, result.event.produced);
        let revisions = fixture
            .store
            .list_discovery_revisions(fixture.project)
            .await
            .unwrap();
        assert_eq!(revisions.len(), 1);
        assert_eq!(revisions[0].id, approved_before_answer.id);
        assert_eq!(revisions[0].approved_at, approved_before_answer.approved_at);
    }

    #[tokio::test]
    async fn same_answer_with_changed_discovery_operations_conflicts_without_writes() {
        let fixture = fixture().await;
        let decision = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:changed-discovery-retry"))
            .await
            .unwrap();
        let operation = |name: &str| {
            crate::domain::DiscoveryBatchOperation::CreatePersona(crate::domain::Persona {
                id: Uuid::new_v4(),
                org_id: fixture.org,
                name: name.into(),
                role: "Role".into(),
                goals: vec![],
                pains: vec![],
                constraints: vec![],
                version: 1,
                origin: crate::domain::Origin::Human,
                created_by: fixture.subject.clone(),
                updated_by: fixture.subject.clone(),
                created_at: Utc::now(),
                updated_at: Utc::now(),
                archived_at: None,
            })
        };
        let first = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.decision.id,
                &crate::domain::DecisionAnswerCommand::discovery(
                    "Same answer",
                    vec![operation("First persona")],
                ),
                Utc::now(),
            )
            .await
            .unwrap();
        let error = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.decision.id,
                &crate::domain::DecisionAnswerCommand::discovery(
                    "Same answer",
                    vec![operation("Changed persona")],
                ),
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Conflict(_)), "{error:?}");
        let event_count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM decision_answer_events WHERE decision_id=$1")
                .bind(decision.decision.id)
                .fetch_one(&fixture.store.pool)
                .await
                .unwrap();
        assert_eq!(event_count, 1);
        let persona_count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM personas WHERE org_id=$1")
                .bind(fixture.org)
                .fetch_one(&fixture.store.pool)
                .await
                .unwrap();
        assert_eq!(persona_count, 1);
        let history = fixture
            .store
            .decision_history(fixture.org, &fixture.subject, decision.decision.id)
            .await
            .unwrap();
        assert_eq!(history.events[0].id, first.event.id);
        assert_eq!(history.decision.answer_state, "answered");
    }

    #[tokio::test]
    async fn invalid_answer_discovery_batch_rolls_back_rows_and_answer_event() {
        let fixture = fixture().await;
        let decision = fixture
            .store
            .file_decision(&draft(&fixture, "scenario:invalid-answer-discovery"))
            .await
            .unwrap();
        let persona_id = Uuid::new_v4();
        let operations = vec![
            crate::store::DiscoveryBatchOperation::CreatePersona(crate::domain::Persona {
                id: persona_id,
                org_id: fixture.org,
                name: "Researcher".into(),
                role: "Role".into(),
                goals: vec![],
                pains: vec![],
                constraints: vec![],
                version: 1,
                origin: crate::domain::Origin::Human,
                created_by: fixture.subject.clone(),
                updated_by: fixture.subject.clone(),
                created_at: Utc::now(),
                updated_at: Utc::now(),
                archived_at: None,
            }),
            crate::store::DiscoveryBatchOperation::AttachPersona {
                project_id: fixture.project,
                persona_id: Uuid::new_v4(),
                version: None,
            },
        ];
        let command = crate::domain::DecisionAnswerCommand::discovery("Product fact", operations);
        let error = fixture
            .store
            .answer_decision(
                fixture.org,
                &fixture.subject,
                decision.decision.id,
                &command,
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(error, Error::DiscoveryBatchOperation { .. }),
            "{error:?}"
        );
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM personas WHERE id=$1")
            .bind(persona_id)
            .fetch_one(&fixture.store.pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
        let history = fixture
            .store
            .decision_history(fixture.org, &fixture.subject, decision.decision.id)
            .await
            .unwrap();
        assert_eq!(history.decision.answer_state, "open");
        assert!(history.events.is_empty());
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
        other_kind.dedupe_key = crate::domain::decision_dedupe_key(
            crate::domain::DecisionKind::Direction,
            Some("scenario:second"),
            None,
            "",
        );
        let second = fixture.store.file_decision(&other_kind).await.unwrap();
        let error = fixture
            .store
            .answer_decisions(
                fixture.org,
                &fixture.subject,
                &[first.decision.id, second.decision.id],
                "wording-drift",
                Utc::now(),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(&error, Error::DecisionBulkFailures { failures, conflict: true }
                if failures.len() == 1 && failures[0].id == second.decision.id),
            "{error:?}"
        );

        let states: Vec<String> =
            sqlx::query_scalar("SELECT answer_state FROM work_items WHERE id=ANY($1) ORDER BY id")
                .bind(vec![first.decision.id, second.decision.id])
                .fetch_all(&fixture.store.pool)
                .await
                .unwrap();
        assert_eq!(states, vec!["open", "open"]);
        let events: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM decision_answer_events WHERE decision_id=ANY($1)",
        )
        .bind(vec![first.decision.id, second.decision.id])
        .fetch_one(&fixture.store.pool)
        .await
        .unwrap();
        assert_eq!(events, 0);
    }
}
