use super::{db_err, PostgresStore};
use crate::domain::{DecisionKind, DecisionOption, ProjectId};
use crate::{Error, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::Row;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerContact {
    pub id: Uuid,
    pub project_id: ProjectId,
    pub label: Option<String>,
    pub language_tag: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerSheetDecision {
    pub decision_id: Uuid,
    pub question: String,
    pub options: Vec<DecisionOption>,
    pub default_applied: Option<String>,
    #[serde(default)]
    pub answer_state: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerSheet {
    pub id: Uuid,
    pub project_id: ProjectId,
    pub contact_id: Uuid,
    pub language_tag: String,
    pub decisions: Vec<CustomerSheetDecision>,
    pub intake_profile_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub link_status: CustomerSheetLinkStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CustomerSheetLinkStatus {
    Active,
    Revoked,
    Expired,
    Unissued,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerIntakeProfile {
    pub id: Uuid,
    pub project_id: ProjectId,
    pub required_fields: Vec<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerIntakeSubmission {
    pub id: Uuid,
    pub project_id: ProjectId,
    pub sheet_id: Option<Uuid>,
    pub profile_id: Uuid,
    pub submitted_at: DateTime<Utc>,
    pub content_digest: String,
    pub header: Vec<String>,
    pub row_count: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerIntakeResult {
    #[serde(flatten)]
    pub submission: CustomerIntakeSubmission,
    pub gaps: Vec<CustomerIntakeGap>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomerIntakeGap {
    pub field: String,
    pub decision_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CustomerSheetLinkLookup {
    Found(CustomerSheet),
    NotFound,
    RateLimited { retry_after: u64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerDataGapDraft {
    pub field: String,
    pub question: String,
}

impl PostgresStore {
    pub async fn list_customer_contacts(&self, project: ProjectId) -> Result<Vec<CustomerContact>> {
        sqlx::query("SELECT * FROM customer_contacts WHERE project_id=$1 ORDER BY created_at,id")
            .bind(project)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?
            .into_iter()
            .map(map_contact)
            .collect()
    }

    pub async fn update_customer_contact(
        &self,
        project: ProjectId,
        id: Uuid,
        label: Option<String>,
        language_tag: String,
    ) -> Result<Option<CustomerContact>> {
        validate_language_tag(&language_tag)?;
        let result = sqlx::query("UPDATE customer_contacts SET label=$3,language_tag=$4,updated_at=now() WHERE project_id=$1 AND id=$2")
            .bind(project).bind(id).bind(label).bind(language_tag.to_ascii_lowercase())
            .execute(&self.pool).await.map_err(db_err)?;
        if result.rows_affected() == 0 {
            return Ok(None);
        }
        self.get_customer_contact(project, id).await
    }

    pub async fn create_customer_contact(&self, contact: CustomerContact) -> Result<()> {
        validate_language_tag(&contact.language_tag)?;
        sqlx::query("INSERT INTO customer_contacts (id, project_id, label, language_tag, created_at, updated_at) VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(contact.id).bind(contact.project_id).bind(contact.label).bind(contact.language_tag.to_ascii_lowercase())
            .bind(contact.created_at).bind(contact.updated_at).execute(&self.pool).await.map_err(db_err)?;
        Ok(())
    }

    pub async fn get_customer_contact(
        &self,
        project: ProjectId,
        id: Uuid,
    ) -> Result<Option<CustomerContact>> {
        sqlx::query("SELECT * FROM customer_contacts WHERE project_id=$1 AND id=$2")
            .bind(project)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .map(|r| {
                Ok(CustomerContact {
                    id: r.try_get("id").map_err(db_err)?,
                    project_id: r.try_get("project_id").map_err(db_err)?,
                    label: r.try_get("label").map_err(db_err)?,
                    language_tag: r.try_get("language_tag").map_err(db_err)?,
                    created_at: r.try_get("created_at").map_err(db_err)?,
                    updated_at: r.try_get("updated_at").map_err(db_err)?,
                })
            })
            .transpose()
    }

    pub async fn create_customer_sheet(&self, sheet: CustomerSheet) -> Result<()> {
        if sheet.decisions.is_empty()
            || sheet.decisions.len() > 50
            || sheet
                .decisions
                .iter()
                .map(|d| d.decision_id)
                .collect::<std::collections::HashSet<_>>()
                .len()
                != sheet.decisions.len()
        {
            return Err(Error::InvalidRequest(
                "customer sheets contain at most 50 distinct decisions".into(),
            ));
        }
        let mut ids = sheet
            .decisions
            .iter()
            .map(|d| d.decision_id)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let language: Option<String> = sqlx::query_scalar(
            "SELECT language_tag FROM customer_contacts WHERE project_id=$1 AND id=$2 FOR UPDATE",
        )
        .bind(sheet.project_id)
        .bind(sheet.contact_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        if language.as_deref() != Some(sheet.language_tag.as_str()) {
            return Err(Error::InvalidRequest(
                "sheet language must match its project contact".into(),
            ));
        }
        let mut snapshot = Vec::with_capacity(ids.len());
        for id in &ids {
            let row = sqlx::query("SELECT question, options, default_applied FROM work_items WHERE project_id=$1 AND id=$2 AND kind='decision' AND audience='customer' AND answer_state='open' FOR UPDATE")
                .bind(sheet.project_id).bind(id).fetch_optional(&mut *tx).await.map_err(db_err)?
                .ok_or_else(|| Error::InvalidRequest("sheet decisions must be open customer decisions in this project".into()))?;
            snapshot.push(CustomerSheetDecision {
                decision_id: *id,
                question: row.try_get("question").map_err(db_err)?,
                options: row
                    .try_get::<Json<Vec<DecisionOption>>, _>("options")
                    .map_err(db_err)?
                    .0,
                default_applied: row.try_get("default_applied").map_err(db_err)?,
                answer_state: Some("open".into()),
            });
        }
        sqlx::query("INSERT INTO customer_sheets (id,project_id,contact_id,language_tag,decisions,intake_profile_id,created_at,expires_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(sheet.id).bind(sheet.project_id).bind(sheet.contact_id).bind(sheet.language_tag).bind(Json(snapshot))
            .bind(sheet.intake_profile_id).bind(sheet.created_at).bind(sheet.expires_at).execute(&mut *tx).await.map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }

    pub async fn get_customer_sheet(
        &self,
        project: ProjectId,
        id: Uuid,
    ) -> Result<Option<CustomerSheet>> {
        let row = sqlx::query("SELECT s.*, CASE WHEN s.expires_at <= now() OR l.expires_at <= now() THEN 'expired' WHEN l.sheet_id IS NULL THEN 'unissued' WHEN l.revoked_at IS NOT NULL THEN 'revoked' ELSE 'active' END AS link_status FROM customer_sheets s LEFT JOIN LATERAL (SELECT sheet_id, revoked_at, expires_at FROM customer_sheet_links WHERE sheet_id=s.id ORDER BY created_at DESC LIMIT 1) l ON TRUE WHERE s.project_id=$1 AND s.id=$2")
            .bind(project)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?;
        match row {
            Some(row) => {
                let mut sheet = map_sheet(row)?;
                self.populate_sheet_answer_states(&mut sheet).await?;
                Ok(Some(sheet))
            }
            None => Ok(None),
        }
    }

    pub async fn list_customer_sheets(&self, project: ProjectId) -> Result<Vec<CustomerSheet>> {
        let rows = sqlx::query("SELECT s.*, CASE WHEN s.expires_at <= now() OR l.expires_at <= now() THEN 'expired' WHEN l.sheet_id IS NULL THEN 'unissued' WHEN l.revoked_at IS NOT NULL THEN 'revoked' ELSE 'active' END AS link_status FROM customer_sheets s LEFT JOIN LATERAL (SELECT sheet_id, revoked_at, expires_at FROM customer_sheet_links WHERE sheet_id=s.id ORDER BY created_at DESC LIMIT 1) l ON TRUE WHERE s.project_id=$1 ORDER BY s.created_at DESC, s.id")
            .bind(project)
            .fetch_all(&self.pool)
            .await
            .map_err(db_err)?;
        let mut sheets = rows
            .into_iter()
            .map(map_sheet)
            .collect::<Result<Vec<_>>>()?;
        for sheet in &mut sheets {
            self.populate_sheet_answer_states(sheet).await?;
        }
        Ok(sheets)
    }

    async fn populate_sheet_answer_states(&self, sheet: &mut CustomerSheet) -> Result<()> {
        let ids = sheet
            .decisions
            .iter()
            .map(|decision| decision.decision_id)
            .collect::<Vec<_>>();
        let states: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT id, answer_state FROM work_items WHERE project_id=$1 AND id=ANY($2) AND kind='decision'",
        )
        .bind(sheet.project_id)
        .bind(ids)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let states = states
            .into_iter()
            .collect::<std::collections::HashMap<_, _>>();
        for decision in &mut sheet.decisions {
            decision.answer_state = states.get(&decision.decision_id).cloned();
        }
        Ok(())
    }

    pub async fn issue_customer_sheet_link(
        &self,
        project: ProjectId,
        sheet: Uuid,
        digest: &str,
        expires: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::InvalidRequest(
                "link digest must be SHA-256 hex".into(),
            ));
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let valid: bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM customer_sheets WHERE project_id=$1 AND id=$2 AND expires_at >= $3 AND expires_at >= $4)").bind(project).bind(sheet).bind(expires).bind(now).fetch_one(&mut *tx).await.map_err(db_err)?;
        if !valid {
            return Err(Error::WorkItemNotFound(sheet));
        }
        sqlx::query("UPDATE customer_sheet_links SET revoked_at=$2 WHERE sheet_id=$1 AND revoked_at IS NULL").bind(sheet).bind(now).execute(&mut *tx).await.map_err(db_err)?;
        sqlx::query(
            "INSERT INTO customer_sheet_links (digest,sheet_id,expires_at) VALUES ($1,$2,$3)",
        )
        .bind(digest)
        .bind(sheet)
        .bind(expires)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(())
    }

    pub async fn customer_sheet_for_link(
        &self,
        digest: &str,
        now: DateTime<Utc>,
    ) -> Result<CustomerSheetLinkLookup> {
        let id: Option<Uuid> = sqlx::query_scalar("UPDATE customer_sheet_links l SET request_times=array_append(ARRAY(SELECT recent.requested_at FROM unnest(l.request_times) AS recent(requested_at) WHERE recent.requested_at > $2 - interval '1 hour'), $2) FROM customer_sheets s JOIN projects p ON p.id=s.project_id JOIN orgs o ON o.id=p.org_id WHERE l.digest=$1 AND s.id=l.sheet_id AND p.deleted_at IS NULL AND o.deleted_at IS NULL AND l.revoked_at IS NULL AND l.expires_at>$2 AND s.expires_at>$2 AND cardinality(ARRAY(SELECT recent.requested_at FROM unnest(l.request_times) AS recent(requested_at) WHERE recent.requested_at > $2 - interval '1 hour')) < 60 RETURNING l.sheet_id")
            .bind(digest).bind(now).fetch_optional(&self.pool).await.map_err(db_err)?;
        match id {
            Some(id) => {
                let sheet =
                    sqlx::query("SELECT *, 'active' AS link_status FROM customer_sheets WHERE id=$1 AND expires_at>$2")
                        .bind(id)
                        .bind(now)
                        .fetch_optional(&self.pool)
                        .await
                        .map_err(db_err)?
                        .map(map_sheet)
                        .transpose()?;
                let mut sheet = sheet;
                if let Some(sheet) = &mut sheet {
                    self.populate_sheet_answer_states(sheet).await?;
                }
                Ok(sheet
                    .map(CustomerSheetLinkLookup::Found)
                    .unwrap_or(CustomerSheetLinkLookup::NotFound))
            }
            None => {
                let retry: Option<i64> = sqlx::query_scalar("SELECT GREATEST(1, CEIL(EXTRACT(EPOCH FROM (MIN(recent.requested_at) + interval '1 hour' - $2))))::bigint FROM customer_sheet_links l JOIN customer_sheets s ON s.id=l.sheet_id JOIN projects p ON p.id=s.project_id JOIN orgs o ON o.id=p.org_id CROSS JOIN LATERAL unnest(l.request_times) AS recent(requested_at) WHERE l.digest=$1 AND l.revoked_at IS NULL AND l.expires_at>$2 AND s.expires_at>$2 AND p.deleted_at IS NULL AND o.deleted_at IS NULL AND recent.requested_at > $2 - interval '1 hour' GROUP BY l.digest HAVING COUNT(*) >= 60")
                    .bind(digest).bind(now).fetch_optional(&self.pool).await.map_err(db_err)?;
                Ok(retry
                    .map(|seconds| CustomerSheetLinkLookup::RateLimited {
                        retry_after: seconds as u64,
                    })
                    .unwrap_or(CustomerSheetLinkLookup::NotFound))
            }
        }
    }

    pub async fn revoke_customer_sheet_link(
        &self,
        project: ProjectId,
        sheet: Uuid,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let result=sqlx::query("UPDATE customer_sheet_links SET revoked_at=$3 WHERE sheet_id=$2 AND revoked_at IS NULL AND EXISTS (SELECT 1 FROM customer_sheets s WHERE s.id=$2 AND s.project_id=$1)")
            .bind(project).bind(sheet).bind(now).execute(&self.pool).await.map_err(db_err)?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn put_customer_intake_profile(
        &self,
        mut profile: CustomerIntakeProfile,
    ) -> Result<()> {
        validate_fields(&profile.required_fields)?;
        profile.required_fields = profile
            .required_fields
            .iter()
            .map(|field| field.trim().to_ascii_lowercase())
            .collect();
        sqlx::query("INSERT INTO customer_intake_profiles (id,project_id,required_fields,updated_at) VALUES ($1,$2,$3,$4) ON CONFLICT (project_id) DO UPDATE SET required_fields=EXCLUDED.required_fields, updated_at=EXCLUDED.updated_at")
            .bind(profile.id).bind(profile.project_id).bind(Json(profile.required_fields)).bind(profile.updated_at).execute(&self.pool).await.map_err(db_err)?;
        Ok(())
    }

    pub async fn get_customer_intake_profile(
        &self,
        project: ProjectId,
    ) -> Result<Option<CustomerIntakeProfile>> {
        sqlx::query("SELECT * FROM customer_intake_profiles WHERE project_id=$1")
            .bind(project)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .map(|r| {
                Ok(CustomerIntakeProfile {
                    id: r.try_get("id").map_err(db_err)?,
                    project_id: r.try_get("project_id").map_err(db_err)?,
                    required_fields: r
                        .try_get::<Json<Vec<String>>, _>("required_fields")
                        .map_err(db_err)?
                        .0,
                    updated_at: r.try_get("updated_at").map_err(db_err)?,
                })
            })
            .transpose()
    }

    pub async fn file_customer_intake(
        &self,
        intake: &CustomerIntakeSubmission,
        stage: Uuid,
        gaps: &[CustomerDataGapDraft],
    ) -> Result<CustomerIntakeResult> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("INSERT INTO customer_intake_summaries (id,project_id,sheet_id,profile_id,submitted_at,content_digest,header,row_count) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(intake.id).bind(intake.project_id).bind(intake.sheet_id).bind(intake.profile_id).bind(intake.submitted_at).bind(&intake.content_digest).bind(Json(&intake.header)).bind(intake.row_count).execute(&mut *tx).await.map_err(db_err)?;
        let drafts = gaps.iter().map(|gap| {
            let field = gap.field.trim().to_ascii_lowercase();
            super::decisions::DecisionDraft {
                id: Uuid::new_v4(),
                project_id: intake.project_id,
                board_stage_id: stage,
                question: gap.question.clone(),
                kind: "data-gap".into(),
                evidence: serde_json::json!({"intake_id": intake.id, "content_digest": intake.content_digest, "header": intake.header, "row_count": intake.row_count, "field": field}),
                attempt_id: Uuid::nil(),
                options: Vec::new(),
                default_applied: None,
                blocking: "informational".into(),
                audience: "customer".into(),
                dedupe_key: crate::domain::decision_dedupe_key(DecisionKind::DataGap, None, None, &field),
                affected_work_item_ids: Vec::new(),
                created_at: intake.submitted_at,
            }
        }).collect::<Vec<_>>();
        let filed = super::decisions::file_decisions_in_tx(&mut tx, &drafts).await?;
        let mut intake_gaps = Vec::new();
        for (gap, result) in gaps.iter().zip(filed) {
            let field = gap.field.trim().to_ascii_lowercase();
            let id = result.decision.id;
            sqlx::query("INSERT INTO customer_intake_gaps (project_id,intake_id,decision_id,field) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING")
                .bind(intake.project_id).bind(intake.id).bind(id).bind(&field)
                .execute(&mut *tx).await.map_err(db_err)?;
            intake_gaps.push(CustomerIntakeGap {
                field: field.clone(),
                decision_id: id,
            });
        }
        tx.commit().await.map_err(db_err)?;
        Ok(CustomerIntakeResult {
            submission: intake.clone(),
            gaps: intake_gaps,
        })
    }

    pub async fn get_customer_intake_summary(
        &self,
        project: ProjectId,
        id: Uuid,
    ) -> Result<Option<CustomerIntakeResult>> {
        let row =
            sqlx::query("SELECT * FROM customer_intake_summaries WHERE project_id=$1 AND id=$2")
                .bind(project)
                .bind(id)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?;
        let Some(r) = row else { return Ok(None) };
        let submission = CustomerIntakeSubmission {
            id: r.try_get("id").map_err(db_err)?,
            project_id: r.try_get("project_id").map_err(db_err)?,
            sheet_id: r.try_get("sheet_id").map_err(db_err)?,
            profile_id: r.try_get("profile_id").map_err(db_err)?,
            submitted_at: r.try_get("submitted_at").map_err(db_err)?,
            content_digest: r.try_get("content_digest").map_err(db_err)?,
            header: r
                .try_get::<Json<Vec<String>>, _>("header")
                .map_err(db_err)?
                .0,
            row_count: r.try_get("row_count").map_err(db_err)?,
        };
        let gaps = sqlx::query("SELECT field, decision_id FROM customer_intake_gaps WHERE project_id=$1 AND intake_id=$2 ORDER BY field")
            .bind(project).bind(id).fetch_all(&self.pool).await.map_err(db_err)?
            .into_iter()
            .map(|row| Ok(CustomerIntakeGap {
                field: row.try_get("field").map_err(db_err)?,
                decision_id: row.try_get("decision_id").map_err(db_err)?,
            }))
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(CustomerIntakeResult { submission, gaps }))
    }

    pub async fn list_customer_intake_summaries(
        &self,
        project: ProjectId,
    ) -> Result<Vec<CustomerIntakeResult>> {
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM customer_intake_summaries WHERE project_id=$1 ORDER BY submitted_at DESC, id",
        )
        .bind(project)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        let mut results = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(result) = self.get_customer_intake_summary(project, id).await? {
                results.push(result);
            }
        }
        Ok(results)
    }
}

fn map_contact(r: sqlx::postgres::PgRow) -> Result<CustomerContact> {
    Ok(CustomerContact {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        label: r.try_get("label").map_err(db_err)?,
        language_tag: r.try_get("language_tag").map_err(db_err)?,
        created_at: r.try_get("created_at").map_err(db_err)?,
        updated_at: r.try_get("updated_at").map_err(db_err)?,
    })
}

fn map_sheet(r: sqlx::postgres::PgRow) -> Result<CustomerSheet> {
    let link_status: String = r.try_get("link_status").map_err(db_err)?;
    Ok(CustomerSheet {
        id: r.try_get("id").map_err(db_err)?,
        project_id: r.try_get("project_id").map_err(db_err)?,
        contact_id: r.try_get("contact_id").map_err(db_err)?,
        language_tag: r.try_get("language_tag").map_err(db_err)?,
        decisions: r
            .try_get::<Json<Vec<CustomerSheetDecision>>, _>("decisions")
            .map_err(db_err)?
            .0,
        intake_profile_id: r.try_get("intake_profile_id").map_err(db_err)?,
        created_at: r.try_get("created_at").map_err(db_err)?,
        expires_at: r.try_get("expires_at").map_err(db_err)?,
        link_status: match link_status.as_str() {
            "active" => CustomerSheetLinkStatus::Active,
            "revoked" => CustomerSheetLinkStatus::Revoked,
            "expired" => CustomerSheetLinkStatus::Expired,
            "unissued" => CustomerSheetLinkStatus::Unissued,
            _ => return Err(Error::Store("invalid customer sheet link status".into())),
        },
    })
}

fn validate_language_tag(tag: &str) -> Result<()> {
    let mut parts = tag.split('-');
    let first = parts.next().unwrap_or_default();
    if !(2..=8).contains(&first.len())
        || !first.bytes().all(|b| b.is_ascii_alphabetic())
        || parts
            .any(|p| p.is_empty() || p.len() > 8 || !p.bytes().all(|b| b.is_ascii_alphanumeric()))
        || tag.len() > 63
    {
        return Err(Error::InvalidRequest("invalid BCP 47 language tag".into()));
    }
    Ok(())
}

fn validate_fields(fields: &[String]) -> Result<()> {
    let normalized = fields
        .iter()
        .map(|f| f.trim().to_ascii_lowercase())
        .collect::<std::collections::HashSet<_>>();
    if fields.is_empty()
        || fields.len() > 100
        || fields
            .iter()
            .any(|f| f.trim().is_empty() || f.trim().len() > 100)
        || normalized.len() != fields.len()
    {
        return Err(Error::InvalidRequest(
            "required fields must be 1 to 100 unique names".into(),
        ));
    }
    Ok(())
}
