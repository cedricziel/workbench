use super::{db_err, PostgresStore};
use crate::domain::{DecisionKind, ProjectId};
use crate::{Error, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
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
    pub options: Vec<Value>,
    pub default_applied: Option<String>,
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
    #[serde(default)]
    pub decision_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomerDataGapDraft {
    pub field: String,
    pub question: String,
}

impl PostgresStore {
    pub async fn create_customer_contact(&self, contact: CustomerContact) -> Result<()> {
        validate_language_tag(&contact.language_tag)?;
        sqlx::query("INSERT INTO customer_contacts (id, project_id, label, language_tag, created_at, updated_at) VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(contact.id).bind(contact.project_id).bind(contact.label).bind(contact.language_tag)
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
        if sheet.decisions.len() > 50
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
        let ids = sheet
            .decisions
            .iter()
            .map(|d| d.decision_id)
            .collect::<Vec<_>>();
        let eligible: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM work_items WHERE project_id=$1 AND id=ANY($2) AND kind='decision' AND audience='customer' AND answer_state='open'")
            .bind(sheet.project_id).bind(&ids).fetch_one(&self.pool).await.map_err(db_err)?;
        if eligible != ids.len() as i64 {
            return Err(Error::InvalidRequest(
                "sheet decisions must be open customer decisions in this project".into(),
            ));
        }
        sqlx::query("INSERT INTO customer_sheets (id,project_id,contact_id,language_tag,decisions,intake_profile_id,created_at,expires_at) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(sheet.id).bind(sheet.project_id).bind(sheet.contact_id).bind(sheet.language_tag).bind(Json(sheet.decisions))
            .bind(sheet.intake_profile_id).bind(sheet.created_at).bind(sheet.expires_at).execute(&self.pool).await.map_err(db_err)?;
        Ok(())
    }

    pub async fn get_customer_sheet(
        &self,
        project: ProjectId,
        id: Uuid,
    ) -> Result<Option<CustomerSheet>> {
        sqlx::query("SELECT * FROM customer_sheets WHERE project_id=$1 AND id=$2")
            .bind(project)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .map(map_sheet)
            .transpose()
    }

    pub async fn issue_customer_sheet_link(
        &self,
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
        let valid: bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM customer_sheets WHERE id=$1 AND expires_at >= $2 AND expires_at >= $3)").bind(sheet).bind(expires).bind(now).fetch_one(&mut *tx).await.map_err(db_err)?;
        if !valid {
            return Err(Error::ProjectNotFound(sheet));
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
    ) -> Result<Option<CustomerSheet>> {
        let id: Option<Uuid> = sqlx::query_scalar("UPDATE customer_sheet_links l SET request_times=array_append(ARRAY(SELECT recent.requested_at FROM unnest(l.request_times) AS recent(requested_at) WHERE recent.requested_at > $2 - interval '1 hour'), $2) WHERE l.digest=$1 AND l.revoked_at IS NULL AND l.expires_at>$2 AND cardinality(ARRAY(SELECT recent.requested_at FROM unnest(l.request_times) AS recent(requested_at) WHERE recent.requested_at > $2 - interval '1 hour')) < 60 RETURNING l.sheet_id")
            .bind(digest).bind(now).fetch_optional(&self.pool).await.map_err(db_err)?;
        match id {
            Some(id) => sqlx::query("SELECT * FROM customer_sheets WHERE id=$1 AND expires_at>$2")
                .bind(id)
                .bind(now)
                .fetch_optional(&self.pool)
                .await
                .map_err(db_err)?
                .map(map_sheet)
                .transpose(),
            None => Ok(None),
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

    pub async fn put_customer_intake_profile(&self, profile: CustomerIntakeProfile) -> Result<()> {
        validate_fields(&profile.required_fields)?;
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
    ) -> Result<CustomerIntakeSubmission> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("INSERT INTO customer_intake_summaries (id,project_id,sheet_id,profile_id,submitted_at,content_digest,header,row_count) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(intake.id).bind(intake.project_id).bind(intake.sheet_id).bind(intake.profile_id).bind(intake.submitted_at).bind(&intake.content_digest).bind(Json(&intake.header)).bind(intake.row_count).execute(&mut *tx).await.map_err(db_err)?;
        let mut result = intake.clone();
        result.decision_ids.clear();
        for gap in gaps {
            let key =
                crate::domain::decision_dedupe_key(DecisionKind::DataGap, None, None, &gap.field);
            let pos:i32=sqlx::query_scalar("SELECT COALESCE(MAX(position)+1,0) FROM work_items WHERE project_id=$1 AND board_stage_id=$2").bind(intake.project_id).bind(stage).fetch_one(&mut *tx).await.map_err(db_err)?;
            let id:Uuid=sqlx::query_scalar("INSERT INTO work_items (id,project_id,board_stage_id,title,kind,position,decision_kind,question,options,blocking,audience,answer_state,dedupe_key,created_at,updated_at) VALUES ($1,$2,$3,$4,'decision',$5,'data-gap',$6,'[]','informational','customer','open',$7,now(),now()) ON CONFLICT (project_id,decision_kind,dedupe_key) WHERE kind='decision' AND answer_state='open' DO UPDATE SET dedupe_key=EXCLUDED.dedupe_key RETURNING id")
                .bind(Uuid::new_v4()).bind(intake.project_id).bind(stage).bind(format!("Missing data: {}",gap.field)).bind(pos).bind(&gap.question).bind(key).fetch_one(&mut *tx).await.map_err(db_err)?;
            sqlx::query("INSERT INTO customer_intake_gaps (project_id,intake_id,decision_id,field) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING").bind(intake.project_id).bind(intake.id).bind(id).bind(&gap.field).execute(&mut *tx).await.map_err(db_err)?;
            if !result.decision_ids.contains(&id) {
                result.decision_ids.push(id);
            }
        }
        sqlx::query("UPDATE customer_intake_summaries SET decision_ids=$2 WHERE id=$1")
            .bind(intake.id)
            .bind(Json(&result.decision_ids))
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(result)
    }

    pub async fn get_customer_intake_summary(
        &self,
        project: ProjectId,
        id: Uuid,
    ) -> Result<Option<CustomerIntakeSubmission>> {
        sqlx::query("SELECT * FROM customer_intake_summaries WHERE project_id=$1 AND id=$2")
            .bind(project)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(db_err)?
            .map(|r| {
                Ok(CustomerIntakeSubmission {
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
                    decision_ids: r
                        .try_get::<Json<Vec<Uuid>>, _>("decision_ids")
                        .map_err(db_err)?
                        .0,
                })
            })
            .transpose()
    }
}

fn map_sheet(r: sqlx::postgres::PgRow) -> Result<CustomerSheet> {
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
    if fields.len() > 100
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
