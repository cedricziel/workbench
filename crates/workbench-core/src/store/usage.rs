use super::{db_err, PostgresStore};
use crate::config::ModelBudgetLimits;
use crate::domain::{model_usage_month, ModelReservation, ModelUsage};
use crate::{Error, Result};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UsageTotals {
    pub usage_tokens: i64,
    pub reserved_tokens: i64,
}

impl PostgresStore {
    pub async fn record_model_usage(&self, usage: ModelUsage) -> Result<bool> {
        validate_usage(&usage)?;
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let org_id: Option<Uuid> =
            sqlx::query_scalar("SELECT org_id FROM projects WHERE id = $1 AND deleted_at IS NULL")
                .bind(usage.project_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
        if org_id != Some(usage.org_id) {
            return Err(Error::Conflict(
                "model usage scope does not match project".into(),
            ));
        }
        let inserted = sqlx::query_scalar::<_, Uuid>(
            "INSERT INTO model_usage
             (id, request_id, org_id, project_id, attempt_id, provider, model,
              input_tokens, output_tokens, month, recorded_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
             ON CONFLICT (provider, request_id) DO NOTHING
             RETURNING id",
        )
        .bind(Uuid::new_v4())
        .bind(&usage.request_id)
        .bind(usage.org_id)
        .bind(usage.project_id)
        .bind(usage.attempt_id)
        .bind(&usage.provider)
        .bind(&usage.model)
        .bind(usage.input_tokens)
        .bind(usage.output_tokens)
        .bind(usage.month)
        .bind(usage.recorded_at)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(_) = inserted else {
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        };
        update_reservation_usage(&mut tx, usage.attempt_id, usage.recorded_at).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    pub async fn model_usage_totals(
        &self,
        org_id: Uuid,
        project_id: Option<Uuid>,
        month: NaiveDate,
    ) -> Result<UsageTotals> {
        if month.day() != 1 {
            return Err(Error::InvalidRequest(
                "model usage month must start on day one".into(),
            ));
        }
        let (usage_tokens, reserved_tokens): (i64, i64) = match project_id {
            Some(project_id) => sqlx::query_as(
                "SELECT
                   COALESCE((SELECT SUM(input_tokens + output_tokens) FROM model_usage
                             WHERE org_id = $1 AND project_id = $2 AND month = $3), 0)::bigint,
                   COALESCE((SELECT SUM(remaining_tokens) FROM model_reservations
                             WHERE org_id = $1 AND project_id = $2 AND month = $3), 0)::bigint",
            )
            .bind(org_id)
            .bind(project_id)
            .bind(month)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?,
            None => sqlx::query_as(
                "SELECT
                   COALESCE((SELECT SUM(input_tokens + output_tokens) FROM model_usage
                             WHERE org_id = $1 AND month = $2), 0)::bigint,
                   COALESCE((SELECT SUM(remaining_tokens) FROM model_reservations
                             WHERE org_id = $1 AND month = $2), 0)::bigint",
            )
            .bind(org_id)
            .bind(month)
            .fetch_one(&self.pool)
            .await
            .map_err(db_err)?,
        };
        Ok(UsageTotals {
            usage_tokens,
            reserved_tokens,
        })
    }

    pub async fn get_model_reservation(
        &self,
        attempt_id: Uuid,
    ) -> Result<Option<ModelReservation>> {
        let row = sqlx::query(
            "SELECT org_id, project_id, attempt_id, month, reserved_tokens, used_tokens,
                    remaining_tokens, released_at, created_at, updated_at
             FROM model_reservations WHERE attempt_id = $1",
        )
        .bind(attempt_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(reservation_from_row).transpose()
    }

    pub async fn reconcile_model_reservation(
        &self,
        attempt_id: Uuid,
        used_tokens: i64,
        at: DateTime<Utc>,
    ) -> Result<Option<ModelReservation>> {
        if used_tokens < 0 {
            return Err(Error::InvalidRequest(
                "used model tokens must not be negative".into(),
            ));
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row = sqlx::query(
            "SELECT reserved_tokens FROM model_reservations WHERE attempt_id = $1 FOR UPDATE",
        )
        .bind(attempt_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(row) = row else {
            tx.commit().await.map_err(db_err)?;
            return Ok(None);
        };
        let reserved: i64 = row.try_get("reserved_tokens").map_err(db_err)?;
        let recorded: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(input_tokens + output_tokens), 0)::bigint
             FROM model_usage WHERE attempt_id = $1",
        )
        .bind(attempt_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        if used_tokens != recorded || used_tokens > reserved {
            return Err(Error::Conflict(
                "reconciled model usage does not match the ledger or exceeds its reservation"
                    .into(),
            ));
        }
        sqlx::query(
            "UPDATE model_reservations
             SET used_tokens = $1, remaining_tokens = 0, released_at = $2, updated_at = $2
             WHERE attempt_id = $3",
        )
        .bind(used_tokens)
        .bind(at)
        .bind(attempt_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        let result = sqlx::query(
            "SELECT org_id, project_id, attempt_id, month, reserved_tokens, used_tokens,
                    remaining_tokens, released_at, created_at, updated_at
             FROM model_reservations WHERE attempt_id = $1",
        )
        .bind(attempt_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(Some(reservation_from_row(&result)?))
    }

    pub async fn release_model_reservation(
        &self,
        attempt_id: Uuid,
        at: DateTime<Utc>,
    ) -> Result<bool> {
        let changed = sqlx::query(
            "UPDATE model_reservations
             SET remaining_tokens = 0, released_at = COALESCE(released_at, $1), updated_at = $1
             WHERE attempt_id = $2 AND remaining_tokens > 0",
        )
        .bind(at)
        .bind(attempt_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(changed.rows_affected() == 1)
    }
}

pub(super) async fn check_attempt_reservation(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    project_id: Uuid,
    month: NaiveDate,
    budgets: ModelBudgetLimits,
) -> Result<Option<(Uuid, i64)>> {
    let Some(tokens) = budgets.max_attempt_tokens() else {
        return Ok(None);
    };
    let org_id: Uuid = sqlx::query_scalar("SELECT org_id FROM projects WHERE id = $1")
        .bind(project_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_err)?
        .ok_or(Error::ProjectNotFound(project_id))?;
    sqlx::query("SELECT id FROM orgs WHERE id = $1 FOR UPDATE")
        .bind(org_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_err)?;
    sqlx::query("SELECT id FROM projects WHERE id = $1 FOR UPDATE")
        .bind(project_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_err)?;
    let totals = totals_in_transaction(tx, org_id, Some(project_id), month).await?;
    if !ModelBudgetLimits::can_reserve(
        budgets.max_project_month_tokens(),
        totals.usage_tokens,
        totals.reserved_tokens,
        tokens,
    ) {
        return Err(Error::Conflict(format!(
            "model token budget exhausted: {}",
            crate::config::MODEL_MAX_TOKENS_PER_PROJECT_MONTH_ENV
        )));
    }
    let totals = totals_in_transaction(tx, org_id, None, month).await?;
    if !ModelBudgetLimits::can_reserve(
        budgets.max_org_month_tokens(),
        totals.usage_tokens,
        totals.reserved_tokens,
        tokens,
    ) {
        return Err(Error::Conflict(format!(
            "model token budget exhausted: {}",
            crate::config::MODEL_MAX_TOKENS_PER_ORG_MONTH_ENV
        )));
    }
    Ok(Some((org_id, tokens)))
}

pub(super) async fn insert_attempt_reservation(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    attempt_id: Uuid,
    project_id: Uuid,
    org_id: Uuid,
    month: NaiveDate,
    tokens: i64,
    at: DateTime<Utc>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO model_reservations
         (attempt_id, org_id, project_id, month, reserved_tokens, used_tokens,
          remaining_tokens, created_at, updated_at)
         VALUES ($1, $2, $3, $4, $5, 0, $5, $6, $6)",
    )
    .bind(attempt_id)
    .bind(org_id)
    .bind(project_id)
    .bind(month)
    .bind(tokens)
    .bind(at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn totals_in_transaction(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    org_id: Uuid,
    project_id: Option<Uuid>,
    month: NaiveDate,
) -> Result<UsageTotals> {
    let (usage_tokens, reserved_tokens): (i64, i64) = match project_id {
        Some(project_id) => sqlx::query_as(
            "SELECT
               COALESCE((SELECT SUM(input_tokens + output_tokens) FROM model_usage
                         WHERE org_id = $1 AND project_id = $2 AND month = $3), 0)::bigint,
               COALESCE((SELECT SUM(remaining_tokens) FROM model_reservations
                         WHERE org_id = $1 AND project_id = $2 AND month = $3), 0)::bigint",
        )
        .bind(org_id)
        .bind(project_id)
        .bind(month)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_err)?,
        None => sqlx::query_as(
            "SELECT
               COALESCE((SELECT SUM(input_tokens + output_tokens) FROM model_usage
                         WHERE org_id = $1 AND month = $2), 0)::bigint,
               COALESCE((SELECT SUM(remaining_tokens) FROM model_reservations
                         WHERE org_id = $1 AND month = $2), 0)::bigint",
        )
        .bind(org_id)
        .bind(month)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_err)?,
    };
    Ok(UsageTotals {
        usage_tokens,
        reserved_tokens,
    })
}

async fn update_reservation_usage(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    attempt_id: Uuid,
    at: DateTime<Utc>,
) -> Result<()> {
    let row = sqlx::query(
        "SELECT reserved_tokens FROM model_reservations WHERE attempt_id = $1 FOR UPDATE",
    )
    .bind(attempt_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    let Some(row) = row else {
        return Ok(());
    };
    let used: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(input_tokens + output_tokens), 0)::bigint
         FROM model_usage WHERE attempt_id = $1",
    )
    .bind(attempt_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)?;
    let reserved: i64 = row.try_get("reserved_tokens").map_err(db_err)?;
    if used > reserved {
        return Err(Error::Conflict(
            "model usage exceeds its attempt reservation".into(),
        ));
    }
    sqlx::query(
        "UPDATE model_reservations SET used_tokens = $1, remaining_tokens = $2, updated_at = $3
         WHERE attempt_id = $4",
    )
    .bind(used)
    .bind(reserved - used)
    .bind(at)
    .bind(attempt_id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

fn validate_usage(usage: &ModelUsage) -> Result<()> {
    if usage.request_id.trim().is_empty()
        || usage.provider.trim().is_empty()
        || usage.model.trim().is_empty()
    {
        return Err(Error::InvalidRequest(
            "model usage identity fields must not be empty".into(),
        ));
    }
    if usage.input_tokens < 0 || usage.output_tokens < 0 || usage.total_tokens().is_none() {
        return Err(Error::InvalidRequest(
            "model usage token counts must be non-negative and fit in i64".into(),
        ));
    }
    if usage.month != model_usage_month(usage.recorded_at) {
        return Err(Error::InvalidRequest(
            "model usage month must match its UTC event time".into(),
        ));
    }
    Ok(())
}

fn reservation_from_row(row: &PgRow) -> Result<ModelReservation> {
    Ok(ModelReservation {
        org_id: row.try_get("org_id").map_err(db_err)?,
        project_id: row.try_get("project_id").map_err(db_err)?,
        attempt_id: row.try_get("attempt_id").map_err(db_err)?,
        month: row.try_get("month").map_err(db_err)?,
        reserved_tokens: row.try_get("reserved_tokens").map_err(db_err)?,
        used_tokens: row.try_get("used_tokens").map_err(db_err)?,
        remaining_tokens: row.try_get("remaining_tokens").map_err(db_err)?,
        released_at: row.try_get("released_at").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
    })
}
