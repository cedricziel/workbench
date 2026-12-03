//! Postgres implementation of [`EventStore`]: webhook deliveries, agent
//! definitions, triggers, and runs.

use crate::agents::{AgentDefinition, Run, RunStatus, Skill, Trigger};
use crate::ports::EventStore;
use crate::store::PostgresStore;
use crate::webhook::{Delivery, DeliveryStatus, Forge, WebhookEventKind};
use crate::{Error, Result};
use async_trait::async_trait;
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::Row;
use uuid::Uuid;

#[async_trait]
impl EventStore for PostgresStore {
    async fn insert_delivery(&self, delivery: Delivery, payload: &str) -> Result<Option<Delivery>> {
        let payload: serde_json::Value = serde_json::from_str(payload)
            .map_err(|err| Error::InvalidRequest(format!("delivery payload is not JSON: {err}")))?;
        let inserted = sqlx::query(
            "INSERT INTO webhook_deliveries
             (id, provider, provider_delivery_id, event, action, repository, number, actor,
              status, reason, run_id, payload, received_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
             ON CONFLICT (provider, provider_delivery_id) DO NOTHING",
        )
        .bind(delivery.id)
        .bind(delivery.provider.as_str())
        .bind(&delivery.provider_delivery_id)
        .bind(&delivery.event)
        .bind(&delivery.action)
        .bind(&delivery.repository)
        .bind(delivery.number.map(|value| value as i64))
        .bind(&delivery.actor)
        .bind(delivery.status.as_str())
        .bind(&delivery.reason)
        .bind(delivery.run_id)
        .bind(Json(payload))
        .bind(delivery.received_at)
        .execute(self.pool())
        .await
        .map_err(db_err)?;
        if inserted.rows_affected() == 1 {
            return Ok(None);
        }
        self.delivery_by_provider(delivery.provider, &delivery.provider_delivery_id)
            .await
    }

    async fn set_delivery_outcome(
        &self,
        id: Uuid,
        status: DeliveryStatus,
        reason: Option<&str>,
        run_id: Option<Uuid>,
    ) -> Result<bool> {
        let changed = sqlx::query(
            "UPDATE webhook_deliveries SET status = $1, reason = $2, run_id = $3 WHERE id = $4",
        )
        .bind(status.as_str())
        .bind(reason)
        .bind(run_id)
        .bind(id)
        .execute(self.pool())
        .await
        .map_err(db_err)?;
        Ok(changed.rows_affected() == 1)
    }

    async fn get_delivery(&self, id: Uuid) -> Result<Option<Delivery>> {
        let row = sqlx::query(
            "SELECT id, provider, provider_delivery_id, event, action, repository, number, actor, status, reason, run_id, received_at FROM webhook_deliveries WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?;
        row.as_ref().map(delivery_from_row).transpose()
    }

    async fn list_deliveries(&self) -> Result<Vec<Delivery>> {
        let rows = sqlx::query(
            "SELECT id, provider, provider_delivery_id, event, action, repository, number, actor, status, reason, run_id, received_at FROM webhook_deliveries ORDER BY seq DESC",
        )
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        rows.iter().map(delivery_from_row).collect()
    }

    async fn insert_agent(&self, agent: AgentDefinition) -> Result<()> {
        sqlx::query(
            "INSERT INTO agents
             (name, description, system_prompt, tools, skills, max_turns, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(&agent.name)
        .bind(&agent.description)
        .bind(&agent.system_prompt)
        .bind(Json(&agent.tools))
        .bind(Json(&agent.skills))
        .bind(agent.max_turns as i32)
        .bind(agent.created_at)
        .bind(agent.updated_at)
        .execute(self.pool())
        .await
        .map_err(constraint_err)?;
        Ok(())
    }

    async fn get_agent(&self, name: &str) -> Result<Option<AgentDefinition>> {
        let row = sqlx::query(
            "SELECT name, description, system_prompt, tools, skills, max_turns, created_at, updated_at FROM agents WHERE name = $1",
        )
        .bind(name)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?;
        row.as_ref().map(agent_from_row).transpose()
    }

    async fn list_agents(&self) -> Result<Vec<AgentDefinition>> {
        let rows = sqlx::query(
            "SELECT name, description, system_prompt, tools, skills, max_turns, created_at, updated_at FROM agents ORDER BY created_at DESC, name ASC",
        )
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        rows.iter().map(agent_from_row).collect()
    }

    async fn update_agent(&self, agent: AgentDefinition) -> Result<bool> {
        let changed = sqlx::query(
            "UPDATE agents
             SET description = $1, system_prompt = $2, tools = $3, skills = $4,
                 max_turns = $5, updated_at = $6
             WHERE name = $7",
        )
        .bind(&agent.description)
        .bind(&agent.system_prompt)
        .bind(Json(&agent.tools))
        .bind(Json(&agent.skills))
        .bind(agent.max_turns as i32)
        .bind(agent.updated_at)
        .bind(&agent.name)
        .execute(self.pool())
        .await
        .map_err(db_err)?;
        Ok(changed.rows_affected() == 1)
    }

    async fn delete_agent(&self, name: &str) -> Result<bool> {
        let changed = sqlx::query("DELETE FROM agents WHERE name = $1")
            .bind(name)
            .execute(self.pool())
            .await
            .map_err(db_err)?;
        Ok(changed.rows_affected() == 1)
    }

    async fn insert_skill(&self, skill: Skill) -> Result<()> {
        sqlx::query(
            "INSERT INTO skills (name, description, body, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(&skill.name)
        .bind(&skill.description)
        .bind(&skill.body)
        .bind(skill.created_at)
        .bind(skill.updated_at)
        .execute(self.pool())
        .await
        .map_err(constraint_err)?;
        Ok(())
    }

    async fn get_skill(&self, name: &str) -> Result<Option<Skill>> {
        let row = sqlx::query(
            "SELECT name, description, body, created_at, updated_at FROM skills WHERE name = $1",
        )
        .bind(name)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?;
        row.as_ref().map(skill_from_row).transpose()
    }

    async fn list_skills(&self) -> Result<Vec<Skill>> {
        let rows = sqlx::query(
            "SELECT name, description, body, created_at, updated_at
             FROM skills ORDER BY created_at DESC, name ASC",
        )
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        rows.iter().map(skill_from_row).collect()
    }

    async fn update_skill(&self, skill: Skill) -> Result<bool> {
        let changed = sqlx::query(
            "UPDATE skills SET description = $1, body = $2, updated_at = $3 WHERE name = $4",
        )
        .bind(&skill.description)
        .bind(&skill.body)
        .bind(skill.updated_at)
        .bind(&skill.name)
        .execute(self.pool())
        .await
        .map_err(db_err)?;
        Ok(changed.rows_affected() == 1)
    }

    async fn delete_skill(&self, name: &str) -> Result<bool> {
        let changed = sqlx::query("DELETE FROM skills WHERE name = $1")
            .bind(name)
            .execute(self.pool())
            .await
            .map_err(db_err)?;
        Ok(changed.rows_affected() == 1)
    }

    async fn insert_trigger(&self, trigger: Trigger) -> Result<()> {
        sqlx::query(
            "INSERT INTO triggers
             (id, name, agent, provider, event, actions, repositories, prompt, enabled,
              created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(trigger.id)
        .bind(&trigger.name)
        .bind(&trigger.agent)
        .bind(trigger.provider.as_str())
        .bind(trigger.event.as_str())
        .bind(Json(&trigger.actions))
        .bind(Json(&trigger.repositories))
        .bind(&trigger.prompt)
        .bind(trigger.enabled)
        .bind(trigger.created_at)
        .bind(trigger.updated_at)
        .execute(self.pool())
        .await
        .map_err(constraint_err)?;
        Ok(())
    }

    async fn get_trigger(&self, id: Uuid) -> Result<Option<Trigger>> {
        let row = sqlx::query(
            "SELECT id, name, agent, provider, event, actions, repositories, prompt, enabled, created_at, updated_at FROM triggers WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?;
        row.as_ref().map(trigger_from_row).transpose()
    }

    async fn list_triggers(&self) -> Result<Vec<Trigger>> {
        let rows = sqlx::query(
            "SELECT id, name, agent, provider, event, actions, repositories, prompt, enabled, created_at, updated_at FROM triggers ORDER BY seq ASC",
        )
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        rows.iter().map(trigger_from_row).collect()
    }

    async fn update_trigger(&self, trigger: Trigger) -> Result<bool> {
        let changed = sqlx::query(
            "UPDATE triggers
             SET name = $1, agent = $2, provider = $3, event = $4, actions = $5,
                 repositories = $6, prompt = $7, enabled = $8, updated_at = $9
             WHERE id = $10",
        )
        .bind(&trigger.name)
        .bind(&trigger.agent)
        .bind(trigger.provider.as_str())
        .bind(trigger.event.as_str())
        .bind(Json(&trigger.actions))
        .bind(Json(&trigger.repositories))
        .bind(&trigger.prompt)
        .bind(trigger.enabled)
        .bind(trigger.updated_at)
        .bind(trigger.id)
        .execute(self.pool())
        .await
        .map_err(db_err)?;
        Ok(changed.rows_affected() == 1)
    }

    async fn delete_trigger(&self, id: Uuid) -> Result<bool> {
        let changed = sqlx::query("DELETE FROM triggers WHERE id = $1")
            .bind(id)
            .execute(self.pool())
            .await
            .map_err(db_err)?;
        Ok(changed.rows_affected() == 1)
    }

    async fn insert_run(&self, run: Run) -> Result<()> {
        sqlx::query(
            "INSERT INTO agent_runs
             (id, delivery_id, agent, trigger, status, repository, number, head_sha,
              prompt, logs, output, error, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
        )
        .bind(run.id)
        .bind(run.delivery_id)
        .bind(&run.agent)
        .bind(&run.trigger)
        .bind(run.status.as_str())
        .bind(&run.repository)
        .bind(run.number.map(|value| value as i64))
        .bind(&run.head_sha)
        .bind(&run.prompt)
        .bind(Json(&run.logs))
        .bind(&run.output)
        .bind(&run.error)
        .bind(run.created_at)
        .bind(run.updated_at)
        .execute(self.pool())
        .await
        .map_err(constraint_err)?;
        Ok(())
    }

    async fn get_run(&self, id: Uuid) -> Result<Option<Run>> {
        let row = sqlx::query(
            "SELECT id, delivery_id, agent, trigger, status, repository, number, head_sha, prompt, logs, output, error, created_at, updated_at FROM agent_runs WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?;
        row.as_ref().map(run_from_row).transpose()
    }

    async fn list_runs(&self) -> Result<Vec<Run>> {
        let rows = sqlx::query(
            "SELECT id, delivery_id, agent, trigger, status, repository, number, head_sha, prompt, logs, output, error, created_at, updated_at FROM agent_runs ORDER BY seq DESC",
        )
        .fetch_all(self.pool())
        .await
        .map_err(db_err)?;
        rows.iter().map(run_from_row).collect()
    }

    async fn update_run(&self, run: Run) -> Result<()> {
        sqlx::query(
            "UPDATE agent_runs
             SET status = $1, logs = $2, output = $3, error = $4, updated_at = $5
             WHERE id = $6",
        )
        .bind(run.status.as_str())
        .bind(Json(&run.logs))
        .bind(&run.output)
        .bind(&run.error)
        .bind(run.updated_at)
        .bind(run.id)
        .execute(self.pool())
        .await
        .map_err(db_err)?;
        Ok(())
    }

    async fn fail_non_terminal_runs(&self, reason: &str) -> Result<usize> {
        let mut failed = 0;
        for mut run in self.list_runs().await? {
            if run.status.is_terminal() {
                continue;
            }
            run.status = RunStatus::Failed;
            run.error = Some(reason.to_string());
            run.log(reason);
            self.update_run(run).await?;
            failed += 1;
        }
        Ok(failed)
    }
}

impl PostgresStore {
    async fn delivery_by_provider(
        &self,
        provider: Forge,
        provider_delivery_id: &str,
    ) -> Result<Option<Delivery>> {
        let row = sqlx::query(
            "SELECT id, provider, provider_delivery_id, event, action, repository, number, actor, status, reason, run_id, received_at FROM webhook_deliveries WHERE provider = $1 AND provider_delivery_id = $2",
        )
        .bind(provider.as_str())
        .bind(provider_delivery_id)
        .fetch_optional(self.pool())
        .await
        .map_err(db_err)?;
        row.as_ref().map(delivery_from_row).transpose()
    }
}

fn delivery_from_row(row: &PgRow) -> Result<Delivery> {
    let provider: String = row.try_get("provider").map_err(db_err)?;
    let status: String = row.try_get("status").map_err(db_err)?;
    let number: Option<i64> = row.try_get("number").map_err(db_err)?;
    Ok(Delivery {
        id: row.try_get("id").map_err(db_err)?,
        provider: parse_forge(&provider)?,
        provider_delivery_id: row.try_get("provider_delivery_id").map_err(db_err)?,
        event: row.try_get("event").map_err(db_err)?,
        action: row.try_get("action").map_err(db_err)?,
        repository: row.try_get("repository").map_err(db_err)?,
        number: number.map(|value| value as u64),
        actor: row.try_get("actor").map_err(db_err)?,
        status: DeliveryStatus::parse(&status)
            .ok_or_else(|| Error::Store(format!("unknown delivery status {status:?}")))?,
        reason: row.try_get("reason").map_err(db_err)?,
        run_id: row.try_get("run_id").map_err(db_err)?,
        received_at: row.try_get("received_at").map_err(db_err)?,
    })
}

fn agent_from_row(row: &PgRow) -> Result<AgentDefinition> {
    let tools: Json<Vec<String>> = row.try_get("tools").map_err(db_err)?;
    let skills: Json<Vec<String>> = row.try_get("skills").map_err(db_err)?;
    let max_turns: i32 = row.try_get("max_turns").map_err(db_err)?;
    Ok(AgentDefinition {
        name: row.try_get("name").map_err(db_err)?,
        description: row.try_get("description").map_err(db_err)?,
        system_prompt: row.try_get("system_prompt").map_err(db_err)?,
        tools: tools.0,
        skills: skills.0,
        max_turns: u8::try_from(max_turns)
            .map_err(|_| Error::Store(format!("agent max_turns out of range: {max_turns}")))?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
    })
}

fn skill_from_row(row: &PgRow) -> Result<Skill> {
    Ok(Skill {
        name: row.try_get("name").map_err(db_err)?,
        description: row.try_get("description").map_err(db_err)?,
        body: row.try_get("body").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
    })
}

fn trigger_from_row(row: &PgRow) -> Result<Trigger> {
    let provider: String = row.try_get("provider").map_err(db_err)?;
    let event: String = row.try_get("event").map_err(db_err)?;
    let actions: Json<Vec<String>> = row.try_get("actions").map_err(db_err)?;
    let repositories: Json<Vec<String>> = row.try_get("repositories").map_err(db_err)?;
    Ok(Trigger {
        id: row.try_get("id").map_err(db_err)?,
        name: row.try_get("name").map_err(db_err)?,
        agent: row.try_get("agent").map_err(db_err)?,
        provider: parse_forge(&provider)?,
        event: WebhookEventKind::parse(&event)
            .ok_or_else(|| Error::Store(format!("unknown trigger event {event:?}")))?,
        actions: actions.0,
        repositories: repositories.0,
        prompt: row.try_get("prompt").map_err(db_err)?,
        enabled: row.try_get("enabled").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
    })
}

fn run_from_row(row: &PgRow) -> Result<Run> {
    let status: String = row.try_get("status").map_err(db_err)?;
    let number: Option<i64> = row.try_get("number").map_err(db_err)?;
    let logs: Json<Vec<crate::domain::LogLine>> = row.try_get("logs").map_err(db_err)?;
    Ok(Run {
        id: row.try_get("id").map_err(db_err)?,
        delivery_id: row.try_get("delivery_id").map_err(db_err)?,
        agent: row.try_get("agent").map_err(db_err)?,
        trigger: row.try_get("trigger").map_err(db_err)?,
        status: RunStatus::parse(&status)
            .ok_or_else(|| Error::Store(format!("unknown run status {status:?}")))?,
        repository: row.try_get("repository").map_err(db_err)?,
        number: number.map(|value| value as u64),
        head_sha: row.try_get("head_sha").map_err(db_err)?,
        prompt: row.try_get("prompt").map_err(db_err)?,
        logs: logs.0,
        output: row.try_get("output").map_err(db_err)?,
        error: row.try_get("error").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
    })
}

fn parse_forge(value: &str) -> Result<Forge> {
    Forge::parse(value).ok_or_else(|| Error::Store(format!("unknown webhook provider {value:?}")))
}

fn db_err(err: sqlx::Error) -> Error {
    Error::Store(err.to_string())
}

fn constraint_err(err: sqlx::Error) -> Error {
    match &err {
        sqlx::Error::Database(inner) if inner.is_unique_violation() => {
            Error::Store(format!("database constraint violated: {err}"))
        }
        _ => db_err(err),
    }
}
