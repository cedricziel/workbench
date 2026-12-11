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
    pub async fn record_model_usage(&self, mut usage: ModelUsage) -> Result<bool> {
        validate_usage(&usage)?;
        usage.month = model_usage_month(usage.recorded_at);
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        if let Some(month) = sqlx::query_scalar::<_, NaiveDate>(
            "SELECT month FROM model_reservations WHERE attempt_id = $1",
        )
        .bind(usage.attempt_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?
        {
            usage.month = month;
        }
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
             (id, request_id, estimated, org_id, project_id, attempt_id, provider, model,
              input_tokens, output_tokens, month, recorded_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
             ON CONFLICT (provider, request_id) DO NOTHING
             RETURNING id",
        )
        .bind(Uuid::new_v4())
        .bind(&usage.request_id)
        .bind(usage.estimated)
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
            let existing = sqlx::query(
                "SELECT estimated, org_id, project_id, attempt_id, model, input_tokens, output_tokens,
                        month, recorded_at
                 FROM model_usage WHERE provider = $1 AND request_id = $2",
            )
            .bind(&usage.provider)
            .bind(&usage.request_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?;
            let same = existing.try_get::<bool, _>("estimated").map_err(db_err)? == usage.estimated
                && existing.try_get::<Uuid, _>("org_id").map_err(db_err)? == usage.org_id
                && existing.try_get::<Uuid, _>("project_id").map_err(db_err)? == usage.project_id
                && existing.try_get::<Uuid, _>("attempt_id").map_err(db_err)? == usage.attempt_id
                && existing.try_get::<String, _>("model").map_err(db_err)? == usage.model
                && existing.try_get::<i64, _>("input_tokens").map_err(db_err)?
                    == usage.input_tokens
                && existing
                    .try_get::<i64, _>("output_tokens")
                    .map_err(db_err)?
                    == usage.output_tokens
                && existing.try_get::<NaiveDate, _>("month").map_err(db_err)? == usage.month
                && existing
                    .try_get::<DateTime<Utc>, _>("recorded_at")
                    .map_err(db_err)?
                    == usage.recorded_at;
            if !same {
                return Err(Error::Conflict(
                    "provider request id was reused with different usage".into(),
                ));
            }
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        };
        update_reservation_usage(&mut tx, usage.attempt_id, usage.recorded_at).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(true)
    }

    pub async fn reserve_model_tokens(&self, attempt_id: Uuid, tokens: i64) -> Result<bool> {
        if tokens <= 0 {
            return Err(Error::InvalidRequest(
                "model token reservation must be positive".into(),
            ));
        }
        let changed = sqlx::query(
            "UPDATE model_reservations
             SET inflight_tokens = inflight_tokens + $1,
                 remaining_tokens = remaining_tokens - $1, updated_at = now()
             WHERE attempt_id = $2 AND released_at IS NULL
               AND remaining_tokens >= $1",
        )
        .bind(tokens)
        .bind(attempt_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(changed.rows_affected() == 1)
    }

    pub async fn release_model_tokens(&self, attempt_id: Uuid, tokens: i64) -> Result<bool> {
        if tokens <= 0 {
            return Err(Error::InvalidRequest(
                "model token reservation must be positive".into(),
            ));
        }
        let changed = sqlx::query(
            "UPDATE model_reservations
             SET inflight_tokens = inflight_tokens - $1,
                 remaining_tokens = GREATEST(reserved_tokens - used_tokens - (inflight_tokens - $1), 0),
                 updated_at = now()
             WHERE attempt_id = $2 AND released_at IS NULL AND inflight_tokens >= $1",
        )
        .bind(tokens)
        .bind(attempt_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(changed.rows_affected() == 1)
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
                   COALESCE((SELECT SUM(remaining_tokens + inflight_tokens) FROM model_reservations
                             WHERE org_id = $1 AND project_id = $2 AND month = $3
                               AND released_at IS NULL), 0)::bigint",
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
                   COALESCE((SELECT SUM(remaining_tokens + inflight_tokens) FROM model_reservations
                             WHERE org_id = $1 AND month = $2 AND released_at IS NULL), 0)::bigint",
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
            "SELECT org_id, project_id, attempt_id, month, reserved_tokens, used_tokens, inflight_tokens, overrun_tokens,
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
        at: DateTime<Utc>,
    ) -> Result<Option<ModelReservation>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let row = sqlx::query(
            "SELECT attempt_id FROM model_reservations WHERE attempt_id = $1 FOR UPDATE",
        )
        .bind(attempt_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(_) = row else {
            tx.commit().await.map_err(db_err)?;
            return Ok(None);
        };
        let recorded: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(input_tokens + output_tokens), 0)::bigint
             FROM model_usage WHERE attempt_id = $1",
        )
        .bind(attempt_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        sqlx::query(
            "UPDATE model_reservations
             SET used_tokens = $1, inflight_tokens = 0,
                 overrun_tokens = GREATEST($1 - reserved_tokens, 0),
                 remaining_tokens = 0, released_at = COALESCE(released_at, $2), updated_at = $2
             WHERE attempt_id = $3",
        )
        .bind(recorded)
        .bind(at)
        .bind(attempt_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        let result = sqlx::query(
            "SELECT org_id, project_id, attempt_id, month, reserved_tokens, used_tokens, inflight_tokens, overrun_tokens,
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
             SET remaining_tokens = 0, inflight_tokens = 0,
                 released_at = COALESCE(released_at, $1), updated_at = $1
             WHERE attempt_id = $2 AND released_at IS NULL",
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
    sqlx::query("SELECT id FROM orgs WHERE id = $1 FOR NO KEY UPDATE")
        .bind(org_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_err)?;
    let totals = totals_in_transaction(tx, org_id, Some(project_id), month).await?;
    if !crate::domain::can_reserve(
        budgets.max_project_month_tokens(),
        totals.usage_tokens,
        totals.reserved_tokens,
        tokens,
    ) {
        return Err(Error::Conflict(
            "model token budget exhausted for project monthly limit".into(),
        ));
    }
    let totals = totals_in_transaction(tx, org_id, None, month).await?;
    if !crate::domain::can_reserve(
        budgets.max_org_month_tokens(),
        totals.usage_tokens,
        totals.reserved_tokens,
        tokens,
    ) {
        return Err(Error::Conflict(
            "model token budget exhausted for organization monthly limit".into(),
        ));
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

pub(super) async fn release_attempt_reservations(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    attempt_ids: &[Uuid],
    at: DateTime<Utc>,
) -> Result<()> {
    if attempt_ids.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE model_reservations SET remaining_tokens = 0, inflight_tokens = 0,
         released_at = COALESCE(released_at, $1), updated_at = $1
         WHERE attempt_id = ANY($2) AND released_at IS NULL",
    )
    .bind(at)
    .bind(attempt_ids)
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
               COALESCE((SELECT SUM(remaining_tokens + inflight_tokens) FROM model_reservations
                         WHERE org_id = $1 AND project_id = $2 AND month = $3
                           AND released_at IS NULL), 0)::bigint",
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
               COALESCE((SELECT SUM(remaining_tokens + inflight_tokens) FROM model_reservations
                         WHERE org_id = $1 AND month = $2 AND released_at IS NULL), 0)::bigint",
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
    let row =
        sqlx::query("SELECT attempt_id FROM model_reservations WHERE attempt_id = $1 FOR UPDATE")
            .bind(attempt_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;
    let Some(_) = row else {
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
    sqlx::query(
        "UPDATE model_reservations
         SET used_tokens = $1, overrun_tokens = GREATEST($1 - reserved_tokens, 0),
             remaining_tokens = CASE WHEN released_at IS NULL
                 THEN GREATEST(reserved_tokens - $1 - inflight_tokens, 0) ELSE 0 END,
             updated_at = $2
         WHERE attempt_id = $3",
    )
    .bind(used)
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
        inflight_tokens: row.try_get("inflight_tokens").map_err(db_err)?,
        overrun_tokens: row.try_get("overrun_tokens").map_err(db_err)?,
        remaining_tokens: row.try_get("remaining_tokens").map_err(db_err)?,
        released_at: row.try_get("released_at").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
    })
}
