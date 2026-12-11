use super::*;
use crate::domain::{
    Actor, ApiToken, CreatedApiToken, CreatedInvite, Invite, Membership, Org, Role,
};

impl PostgresStore {
    pub(super) async fn list_workers(&self) -> Result<Vec<crate::domain::WorkerRecord>> {
        use crate::domain::{WorkerIdentity, WorkerRecord, WorkerToken};
        use sqlx::types::Json;
        let workers = sqlx::query(
            "SELECT w.id, w.name, w.created_at, w.disabled_at,
             COALESCE(jsonb_agg(jsonb_build_object('id',t.id,'worker_id',t.worker_id,
               'created_at',t.created_at,'revoked_at',t.revoked_at)
               ORDER BY t.created_at DESC,t.id) FILTER (WHERE t.id IS NOT NULL), '[]'::jsonb) AS tokens
             FROM workers w LEFT JOIN worker_tokens t ON t.worker_id=w.id
             GROUP BY w.id ORDER BY w.created_at,w.id",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        workers
            .iter()
            .map(|row| {
                let tokens: Json<Vec<WorkerToken>> = row.try_get("tokens").map_err(db_err)?;
                Ok(WorkerRecord {
                    worker: WorkerIdentity {
                        id: row.try_get("id").map_err(db_err)?,
                        name: row.try_get("name").map_err(db_err)?,
                        created_at: row.try_get("created_at").map_err(db_err)?,
                        disabled_at: row.try_get("disabled_at").map_err(db_err)?,
                    },
                    tokens: tokens.0,
                })
            })
            .collect()
    }

    pub(super) async fn issue_worker_token(
        &self,
        worker_id: Uuid,
    ) -> Result<Option<crate::domain::CreatedWorkerToken>> {
        use crate::domain::{CreatedWorkerToken, WorkerToken};
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM workers WHERE id=$1 AND disabled_at IS NULL)",
        )
        .bind(worker_id)
        .fetch_one(&self.pool)
        .await
        .map_err(db_err)?;
        if !active {
            return Ok(None);
        }
        let value = format!("wbw_{}", crate::auth::random_session_token());
        let token_hash = crate::auth::hash_session_token(&value);
        let token = WorkerToken {
            id: Uuid::new_v4(),
            worker_id,
            token_hash: token_hash.clone(),
            created_at: crate::domain::now(),
            revoked_at: None,
        };
        sqlx::query(
            "INSERT INTO worker_tokens (id, worker_id, token_hash, created_at)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(token.id)
        .bind(token.worker_id)
        .bind(token_hash)
        .bind(token.created_at)
        .execute(&self.pool)
        .await
        .map_err(|_| Error::Conflict("worker token could not be stored".into()))?;
        Ok(Some(CreatedWorkerToken { token, value }))
    }

    pub(super) async fn revoke_worker_token(
        &self,
        worker_id: Uuid,
        token_id: Uuid,
    ) -> Result<bool> {
        let changed = sqlx::query(
            "UPDATE worker_tokens SET revoked_at=$1 WHERE worker_id=$2 AND id=$3 AND revoked_at IS NULL",
        )
        .bind(crate::domain::now())
        .bind(worker_id)
        .bind(token_id)
        .execute(&self.pool)
        .await
        .map_err(db_err)?
        .rows_affected()
            > 0;
        Ok(changed)
    }

    pub(super) async fn authenticate_worker_token(
        &self,
        token: &str,
    ) -> Result<Option<crate::domain::WorkerIdentity>> {
        if !token.starts_with("wbw_") {
            return Ok(None);
        }
        let hash = crate::auth::hash_session_token(token);
        let row = sqlx::query(
            "SELECT w.id, w.name, w.created_at, w.disabled_at
             FROM worker_tokens t JOIN workers w ON w.id=t.worker_id
             WHERE t.token_hash=$1 AND t.revoked_at IS NULL AND w.disabled_at IS NULL",
        )
        .bind(hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.map(|row| {
            Ok(crate::domain::WorkerIdentity {
                id: row.try_get("id").map_err(db_err)?,
                name: row.try_get("name").map_err(db_err)?,
                created_at: row.try_get("created_at").map_err(db_err)?,
                disabled_at: row.try_get("disabled_at").map_err(db_err)?,
            })
        })
        .transpose()
    }

    pub(super) async fn actor_for_subject(&self, subject: &str, username: &str) -> Result<Actor> {
        let rows = sqlx::query(
            "SELECT m.org_id, m.subject, m.username, m.role, m.created_at
             FROM memberships m JOIN orgs o ON o.id = m.org_id
             WHERE m.subject = $1 AND o.deleted_at IS NULL
             ORDER BY m.created_at, m.org_id",
        )
        .bind(subject)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(Actor::new(
            subject,
            username,
            rows.iter().map(map_membership).collect::<Result<_>>()?,
        ))
    }

    pub(super) async fn create_api_token(
        &self,
        subject: &str,
        username: &str,
        name: &str,
    ) -> Result<CreatedApiToken> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::InvalidRequest("token name must not be empty".into()));
        }
        let token_value = crate::auth::random_session_token();
        let token_hash = crate::auth::hash_session_token(&token_value);
        let created_at = crate::domain::now();
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO api_tokens (id, subject, username, name, token_hash, created_at)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(subject)
        .bind(username)
        .bind(name)
        .bind(&token_hash)
        .bind(created_at)
        .execute(&self.pool)
        .await
        .map_err(|_| Error::Conflict("API token could not be stored".into()))?;
        Ok(CreatedApiToken {
            token: ApiToken::new(id, subject, name, token_hash, created_at),
            value: token_value,
        })
    }

    pub(super) async fn list_api_tokens(&self, subject: &str) -> Result<Vec<ApiToken>> {
        let rows = sqlx::query(
            "SELECT id, subject, name, token_hash, created_at, revoked_at
             FROM api_tokens WHERE subject = $1 ORDER BY created_at DESC, id",
        )
        .bind(subject)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(map_api_token).collect()
    }

    pub(super) async fn revoke_api_token(&self, subject: &str, id: Uuid) -> Result<bool> {
        let changed = sqlx::query(
            "UPDATE api_tokens SET revoked_at = $3 WHERE id = $1 AND subject = $2
             AND revoked_at IS NULL",
        )
        .bind(id)
        .bind(subject)
        .bind(crate::domain::now())
        .execute(&self.pool)
        .await
        .map_err(db_err)?
        .rows_affected()
            > 0;
        Ok(changed)
    }

    pub(super) async fn lookup_api_token(&self, token_hash: &str) -> Result<Option<Actor>> {
        let row = sqlx::query(
            "SELECT id, subject, username FROM api_tokens
             WHERE token_hash = $1 AND revoked_at IS NULL",
        )
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let subject: String = row.try_get("subject").map_err(db_err)?;
        let username: String = row.try_get("username").map_err(db_err)?;
        let memberships = sqlx::query(
            "SELECT m.org_id, m.subject, m.username, m.role, m.created_at
             FROM memberships m JOIN orgs o ON o.id = m.org_id
             WHERE m.subject = $1 AND o.deleted_at IS NULL",
        )
        .bind(&subject)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        Ok(Some(Actor::new(
            subject,
            username,
            memberships
                .iter()
                .map(map_membership)
                .collect::<Result<_>>()?,
        )))
    }

    pub(super) async fn create_invite(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        role: Role,
    ) -> Result<CreatedInvite> {
        if role == Role::Owner {
            return Err(Error::InvalidRequest(
                "invites cannot grant owner role".into(),
            ));
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        require_org_role(&mut tx, org_id, actor_subject, Role::Admin).await?;
        let token = crate::auth::random_session_token();
        let token_hash = crate::auth::hash_session_token(&token);
        let created_at = crate::domain::now();
        let expires_at = created_at + chrono::Duration::hours(168);
        let invite = Invite::new(
            org_id,
            role,
            actor_subject,
            &token_hash,
            created_at,
            expires_at,
        );
        sqlx::query(
            "INSERT INTO invites
             (id, org_id, role, token_hash, created_by, created_at, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(invite.id)
        .bind(org_id)
        .bind(role.as_str())
        .bind(&token_hash)
        .bind(actor_subject)
        .bind(created_at)
        .bind(expires_at)
        .execute(&mut *tx)
        .await
        .map_err(|_| Error::Conflict("invite could not be stored".into()))?;
        tx.commit().await.map_err(db_err)?;
        Ok(CreatedInvite { invite, token })
    }

    pub(super) async fn list_invites(
        &self,
        org_id: Uuid,
        actor_subject: &str,
    ) -> Result<Vec<Invite>> {
        require_org_role_pool(&self.pool, org_id, actor_subject, Role::Admin).await?;
        let rows = sqlx::query(
            "SELECT id, org_id, role, token_hash, created_by, created_at, expires_at,
                    redeemed_by, redeemed_at, revoked_at
             FROM invites WHERE org_id = $1 ORDER BY created_at DESC, id",
        )
        .bind(org_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(map_invite).collect()
    }

    pub(super) async fn revoke_invite(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        invite_id: Uuid,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        require_org_role(&mut tx, org_id, actor_subject, Role::Admin).await?;
        let changed = sqlx::query(
            "UPDATE invites SET revoked_at = $3 WHERE id = $1 AND org_id = $2
             AND redeemed_at IS NULL AND revoked_at IS NULL",
        )
        .bind(invite_id)
        .bind(org_id)
        .bind(crate::domain::now())
        .execute(&mut *tx)
        .await
        .map_err(db_err)?
        .rows_affected()
            > 0;
        tx.commit().await.map_err(db_err)?;
        Ok(changed)
    }

    pub(super) async fn redeem_invite(
        &self,
        token: &str,
        subject: &str,
        username: &str,
    ) -> Result<Membership> {
        let token_hash = crate::auth::hash_session_token(token);
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        let org_id =
            sqlx::query_scalar::<_, Uuid>("SELECT org_id FROM invites WHERE token_hash = $1")
                .bind(&token_hash)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?
                .ok_or(Error::InviteTokenNotFound)?;
        lock_live_org(&mut tx, org_id).await?;
        let row = sqlx::query(
            "SELECT id, org_id, role, token_hash, created_by, created_at, expires_at,
                    redeemed_by, redeemed_at, revoked_at
             FROM invites WHERE token_hash = $1 FOR UPDATE",
        )
        .bind(token_hash)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(row) = row else {
            return Err(Error::InviteTokenNotFound);
        };
        let invite = map_invite(&row)?;
        if invite.revoked_at.is_some() {
            return Err(Error::InviteNotFound(invite.id));
        }
        if invite.expires_at <= crate::domain::now() || invite.redeemed_at.is_some() {
            return Err(Error::Gone("invite expired or already redeemed".into()));
        }
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM memberships WHERE org_id = $1 AND subject = $2)",
        )
        .bind(invite.org_id)
        .bind(subject)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        if exists {
            return Err(Error::Conflict("subject is already a member".into()));
        }
        let now = crate::domain::now();
        sqlx::query("UPDATE invites SET redeemed_by = $2, redeemed_at = $3 WHERE id = $1")
            .bind(invite.id)
            .bind(subject)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let row = sqlx::query(
            "INSERT INTO memberships (org_id, subject, username, role, created_at)
             VALUES ($1, $2, $3, $4, $5)
             RETURNING org_id, subject, username, role, created_at",
        )
        .bind(invite.org_id)
        .bind(subject)
        .bind(username)
        .bind(invite.role.as_str())
        .bind(now)
        .fetch_one(&mut *tx)
        .await
        .map_err(constraint_err)?;
        tx.commit().await.map_err(db_err)?;
        map_membership(&row)
    }

    pub(super) async fn create_org(
        &self,
        name: Option<&str>,
        creator_subject: &str,
        creator_username: &str,
    ) -> Result<Org> {
        let name = name.unwrap_or("org").trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(Error::InvalidRequest(
                "org name must contain 1 to 80 characters".into(),
            ));
        }
        let now = crate::domain::now();
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(SCHEMA_LOCK_KEY + 1)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let rows = sqlx::query_scalar::<_, String>("SELECT slug FROM orgs")
            .fetch_all(&mut *tx)
            .await
            .map_err(db_err)?;
        let slug_base = if crate::domain::slugify(name).is_empty() {
            "org"
        } else {
            name
        };
        let slug = crate::domain::allocate_slug(
            Some(slug_base),
            &rows.into_iter().collect::<std::collections::HashSet<_>>(),
        );
        let org = Org {
            id: Uuid::new_v4(),
            slug,
            name: name.into(),
            created_by: creator_subject.into(),
            created_at: now,
            updated_at: now,
            deleted_at: None,
        };
        sqlx::query(
            "INSERT INTO orgs (id, slug, name, created_by, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $5)",
        )
        .bind(org.id)
        .bind(&org.slug)
        .bind(&org.name)
        .bind(&org.created_by)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(constraint_err)?;
        sqlx::query(
            "INSERT INTO memberships (org_id, subject, username, role, created_at)
             VALUES ($1, $2, $3, 'owner', $4)",
        )
        .bind(org.id)
        .bind(creator_subject)
        .bind(creator_username)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(org)
    }

    pub(super) async fn list_orgs(&self, subject: &str) -> Result<Vec<crate::domain::OrgWithRole>> {
        let rows = sqlx::query(
            "SELECT o.id, o.slug, o.name, o.created_by, o.created_at, o.updated_at, o.deleted_at,
                    m.role
             FROM orgs o JOIN memberships m ON m.org_id = o.id
             WHERE m.subject = $1 AND o.deleted_at IS NULL ORDER BY o.created_at DESC, o.id",
        )
        .bind(subject)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter()
            .map(|row| {
                let role: String = row.try_get("role").map_err(db_err)?;
                let role = Role::parse(&role)
                    .ok_or_else(|| Error::Store(format!("unknown membership role {role}")))?;
                Ok(crate::domain::OrgWithRole {
                    org: map_org(row)?,
                    role,
                })
            })
            .collect()
    }

    pub(super) async fn get_org(&self, id: Uuid, subject: &str) -> Result<Option<Org>> {
        let row = sqlx::query(
            "SELECT o.id, o.slug, o.name, o.created_by, o.created_at, o.updated_at, o.deleted_at
             FROM orgs o JOIN memberships m ON m.org_id = o.id
             WHERE o.id = $1 AND m.subject = $2 AND o.deleted_at IS NULL",
        )
        .bind(id)
        .bind(subject)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_err)?;
        row.as_ref().map(map_org).transpose()
    }

    pub(super) async fn rename_org(
        &self,
        id: Uuid,
        actor_subject: &str,
        name: &str,
    ) -> Result<Option<Org>> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(Error::InvalidRequest(
                "org name must contain 1 to 80 characters".into(),
            ));
        }
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        require_org_role(&mut tx, id, actor_subject, Role::Admin).await?;
        let row = sqlx::query(
            "UPDATE orgs SET name = $2, updated_at = $3 WHERE id = $1 AND deleted_at IS NULL
             RETURNING id, slug, name, created_by, created_at, updated_at, deleted_at",
        )
        .bind(id)
        .bind(name)
        .bind(crate::domain::now())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        row.as_ref().map(map_org).transpose()
    }

    pub(super) async fn soft_delete_org(&self, id: Uuid, actor_subject: &str) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        require_org_role(&mut tx, id, actor_subject, Role::Owner).await?;
        if org_has_live_projects(&mut tx, id).await? {
            return Err(Error::Conflict("org still has live projects".into()));
        }
        let changed = sqlx::query(
            "UPDATE orgs SET deleted_at = $2, updated_at = $2
             WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(id)
        .bind(crate::domain::now())
        .execute(&mut *tx)
        .await
        .map_err(db_err)?
        .rows_affected()
            > 0;
        tx.commit().await.map_err(db_err)?;
        Ok(changed)
    }

    pub(super) async fn list_memberships(
        &self,
        org_id: Uuid,
        actor_subject: &str,
    ) -> Result<Vec<Membership>> {
        require_org_role_pool(&self.pool, org_id, actor_subject, Role::Admin).await?;
        let rows = sqlx::query(
            "SELECT org_id, subject, username, role, created_at FROM memberships
             WHERE org_id = $1 ORDER BY created_at, subject",
        )
        .bind(org_id)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(map_membership).collect()
    }

    pub(super) async fn change_membership_role(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        subject: &str,
        role: Role,
    ) -> Result<Option<Membership>> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        require_org_role(&mut tx, org_id, actor_subject, Role::Owner).await?;
        let target = sqlx::query(
            "SELECT org_id, subject, username, role, created_at FROM memberships
             WHERE org_id = $1 AND subject = $2 FOR UPDATE",
        )
        .bind(org_id)
        .bind(subject)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(target) = target else {
            tx.commit().await.map_err(db_err)?;
            return Ok(None);
        };
        let target = map_membership(&target)?;
        if target.role == Role::Owner && role != Role::Owner {
            ensure_another_owner(&mut tx, org_id, subject).await?;
        }
        let row = sqlx::query(
            "UPDATE memberships SET role = $3 WHERE org_id = $1 AND subject = $2
             RETURNING org_id, subject, username, role, created_at",
        )
        .bind(org_id)
        .bind(subject)
        .bind(role.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        Ok(Some(map_membership(&row)?))
    }

    pub(super) async fn remove_membership(
        &self,
        org_id: Uuid,
        actor_subject: &str,
        subject: &str,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await.map_err(db_err)?;
        lock_live_org(&mut tx, org_id).await?;
        let actor_role = org_role(&mut tx, org_id, actor_subject).await?;
        let target = sqlx::query_scalar::<_, String>(
            "SELECT role FROM memberships WHERE org_id = $1 AND subject = $2 FOR UPDATE",
        )
        .bind(org_id)
        .bind(subject)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        let Some(target) = target.and_then(|r| Role::parse(&r)) else {
            tx.commit().await.map_err(db_err)?;
            return Ok(false);
        };
        if actor_subject != subject {
            if actor_role == Role::Admin && target != Role::Member {
                return Err(Error::Forbidden("admins may remove members only".into()));
            }
            if actor_role != Role::Admin && actor_role != Role::Owner {
                return Err(Error::Forbidden("admin or owner role required".into()));
            }
        }
        if target == Role::Owner {
            ensure_another_owner(&mut tx, org_id, subject).await?;
        }
        let deleted = sqlx::query("DELETE FROM memberships WHERE org_id = $1 AND subject = $2")
            .bind(org_id)
            .bind(subject)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?
            .rows_affected()
            > 0;
        tx.commit().await.map_err(db_err)?;
        Ok(deleted)
    }
}

fn map_org(row: &PgRow) -> Result<Org> {
    Ok(Org {
        id: row.try_get("id").map_err(db_err)?,
        slug: row.try_get("slug").map_err(db_err)?,
        name: row.try_get("name").map_err(db_err)?,
        created_by: row.try_get("created_by").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        updated_at: row.try_get("updated_at").map_err(db_err)?,
        deleted_at: row.try_get("deleted_at").map_err(db_err)?,
    })
}

fn map_membership(row: &PgRow) -> Result<Membership> {
    let role: String = row.try_get("role").map_err(db_err)?;
    let role = Role::parse(&role)
        .ok_or_else(|| Error::Store(format!("unknown membership role {role}")))?;
    Ok(Membership {
        org_id: row.try_get("org_id").map_err(db_err)?,
        subject: row.try_get("subject").map_err(db_err)?,
        username: row.try_get("username").map_err(db_err)?,
        role,
        created_at: row.try_get("created_at").map_err(db_err)?,
    })
}

fn map_invite(row: &PgRow) -> Result<Invite> {
    let role: String = row.try_get("role").map_err(db_err)?;
    let role =
        Role::parse(&role).ok_or_else(|| Error::Store(format!("unknown invite role {role}")))?;
    Ok(Invite {
        id: row.try_get("id").map_err(db_err)?,
        org_id: row.try_get("org_id").map_err(db_err)?,
        role,
        token_hash: row.try_get("token_hash").map_err(db_err)?,
        created_by: row.try_get("created_by").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        expires_at: row.try_get("expires_at").map_err(db_err)?,
        redeemed_by: row.try_get("redeemed_by").map_err(db_err)?,
        redeemed_at: row.try_get("redeemed_at").map_err(db_err)?,
        revoked_at: row.try_get("revoked_at").map_err(db_err)?,
    })
}

fn map_api_token(row: &PgRow) -> Result<ApiToken> {
    Ok(ApiToken {
        id: row.try_get("id").map_err(db_err)?,
        subject: row.try_get("subject").map_err(db_err)?,
        name: row.try_get("name").map_err(db_err)?,
        token_hash: row.try_get("token_hash").map_err(db_err)?,
        created_at: row.try_get("created_at").map_err(db_err)?,
        revoked_at: row.try_get("revoked_at").map_err(db_err)?,
    })
}

async fn org_role(tx: &mut Transaction<'_, Postgres>, org_id: Uuid, subject: &str) -> Result<Role> {
    let row = sqlx::query_scalar::<_, String>(
        "SELECT m.role FROM memberships m JOIN orgs o ON o.id = m.org_id
         WHERE m.org_id = $1 AND m.subject = $2 AND o.deleted_at IS NULL",
    )
    .bind(org_id)
    .bind(subject)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    row.and_then(|role| Role::parse(&role))
        .ok_or(Error::OrgNotFound(org_id))
}

pub(super) async fn require_org_role(
    tx: &mut Transaction<'_, Postgres>,
    org_id: Uuid,
    subject: &str,
    required: Role,
) -> Result<Role> {
    lock_live_org(tx, org_id).await?;
    let role = org_role(tx, org_id, subject).await?;
    if role < required {
        return Err(Error::Forbidden(format!("{required:?} role required")));
    }
    Ok(role)
}

async fn lock_live_org(tx: &mut Transaction<'_, Postgres>, org_id: Uuid) -> Result<()> {
    let found = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM orgs WHERE id = $1 AND deleted_at IS NULL FOR UPDATE",
    )
    .bind(org_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    found.map(|_| ()).ok_or(Error::OrgNotFound(org_id))
}

async fn require_org_role_pool(
    pool: &PgPool,
    org_id: Uuid,
    subject: &str,
    required: Role,
) -> Result<Role> {
    let row = sqlx::query_scalar::<_, String>(
        "SELECT m.role FROM memberships m JOIN orgs o ON o.id = m.org_id
         WHERE m.org_id = $1 AND m.subject = $2 AND o.deleted_at IS NULL",
    )
    .bind(org_id)
    .bind(subject)
    .fetch_optional(pool)
    .await
    .map_err(db_err)?;
    let role = row
        .and_then(|role| Role::parse(&role))
        .ok_or(Error::OrgNotFound(org_id))?;
    if role < required {
        return Err(Error::Forbidden(format!("{required:?} role required")));
    }
    Ok(role)
}

async fn ensure_another_owner(
    tx: &mut Transaction<'_, Postgres>,
    org_id: Uuid,
    subject: &str,
) -> Result<()> {
    let owners: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM memberships WHERE org_id = $1 AND role = 'owner' AND subject <> $2",
    )
    .bind(org_id)
    .bind(subject)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)?;
    if owners == 0 {
        return Err(Error::Conflict("org must keep at least one owner".into()));
    }
    Ok(())
}

async fn org_has_live_projects(tx: &mut Transaction<'_, Postgres>, org_id: Uuid) -> Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM projects WHERE org_id = $1 AND deleted_at IS NULL)",
    )
    .bind(org_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TestDatabase;

    async fn store() -> (TestDatabase, PostgresStore) {
        let db = TestDatabase::start().await;
        let store = PostgresStore::connect(db.url()).await.unwrap();
        (db, store)
    }

    async fn org(store: &PostgresStore) -> Org {
        store
            .create_org(Some("Acme"), "owner-sub", "owner")
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn org_deletion_ignores_projects_owned_by_another_org() {
        let (_db, store) = store().await;
        let empty = org(&store).await;
        let occupied = store
            .create_org(Some("Beta"), "owner-sub", "owner")
            .await
            .unwrap();
        let project = crate::domain::Project::with_org(
            occupied.id,
            "beta",
            "notes",
            "Notes",
            "file:///repos/beta-notes.git",
            crate::domain::RepositoryOrigin::Managed,
        );
        store.insert_project(project).await.unwrap();

        assert!(store.soft_delete_org(empty.id, "owner-sub").await.unwrap());
        assert!(store
            .get_org(occupied.id, "owner-sub")
            .await
            .unwrap()
            .is_some());
    }

    async fn add_membership(store: &PostgresStore, org_id: Uuid, subject: &str, role: Role) {
        sqlx::query(
            "INSERT INTO memberships (org_id, subject, username, role, created_at)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(org_id)
        .bind(subject)
        .bind(subject)
        .bind(role.as_str())
        .bind(crate::domain::now())
        .execute(store.pool())
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn tenancy_schema_creates_all_tables_and_bumps_version() {
        let db = TestDatabase::start().await;
        let store = PostgresStore::connect(db.url()).await.unwrap();
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT table_name FROM information_schema.tables
             WHERE table_schema = 'public' AND table_name = ANY($1)",
        )
        .bind(vec!["orgs", "memberships", "invites", "api_tokens"])
        .fetch_all(store.pool())
        .await
        .unwrap();
        assert_eq!(rows.len(), 4);
        let org_count = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM orgs")
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(org_count, 0);
        let version = sqlx::query_scalar::<_, i32>("SELECT version FROM workbench_schema")
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }

    #[tokio::test]
    async fn org_creation_allocates_slug_and_writes_the_first_owner() {
        let (_db, store) = store().await;
        let first = org(&store).await;
        let second = store
            .create_org(Some("Acme"), "other-sub", "other")
            .await
            .unwrap();
        let defaulted = store.create_org(None, "third-sub", "third").await.unwrap();
        assert_eq!(
            (first.slug.as_str(), second.slug.as_str()),
            ("acme", "acme-2")
        );
        assert_eq!(
            (defaulted.name.as_str(), defaulted.slug.as_str()),
            ("org", "org")
        );
        let owner = store.list_memberships(first.id, "owner-sub").await.unwrap();
        assert_eq!(owner.len(), 1);
        assert_eq!(owner[0].role, Role::Owner);
        assert_eq!(owner[0].subject, "owner-sub");
        let duplicate = sqlx::query(
            "INSERT INTO memberships (org_id, subject, username, role, created_at)
             VALUES ($1, 'owner-sub', 'owner', 'member', $2)",
        )
        .bind(first.id)
        .bind(crate::domain::now())
        .execute(store.pool())
        .await;
        assert!(duplicate.is_err());
        assert_eq!(
            store.list_orgs("other-sub").await.unwrap(),
            vec![crate::domain::OrgWithRole {
                org: second.clone(),
                role: Role::Owner,
            }]
        );
        assert!(store.list_orgs("stranger").await.unwrap().is_empty());
        assert!(store.get_org(first.id, "stranger").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn org_rename_preserves_slug_and_requires_admin_role() {
        let (_db, store) = store().await;
        let org = org(&store).await;
        add_membership(&store, org.id, "member", Role::Member).await;
        add_membership(&store, org.id, "admin", Role::Admin).await;
        let renamed = store
            .rename_org(org.id, "admin", "Acme Labs")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(renamed.slug, "acme");
        assert_eq!(renamed.name, "Acme Labs");
        assert!(matches!(
            store.rename_org(org.id, "member", "Nope").await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn org_delete_hides_empty_org_and_conflicts_while_a_project_is_live() {
        let (_db, store) = store().await;
        let empty = org(&store).await;
        assert!(store.soft_delete_org(empty.id, "owner-sub").await.unwrap());
        assert!(store
            .get_org(empty.id, "owner-sub")
            .await
            .unwrap()
            .is_none());
        assert!(store.list_orgs("owner-sub").await.unwrap().is_empty());

        let live = store
            .create_org(Some("Project org"), "project-owner", "owner")
            .await
            .unwrap();
        let project = Project::with_org(
            live.id,
            "project-org",
            "unassigned",
            "Unassigned",
            "file:///repo.git",
            crate::domain::RepositoryOrigin::Managed,
        );
        Store::insert_project(
            &store,
            project.clone(),
            crate::domain::default_board_stages(project.id),
        )
        .await
        .unwrap();
        assert!(matches!(
            store.soft_delete_org(live.id, "project-owner").await,
            Err(Error::Conflict(_))
        ));
        assert!(store
            .get_org(live.id, "project-owner")
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn membership_role_changes_and_removals_preserve_an_owner() {
        let (_db, store) = store().await;
        let org = org(&store).await;
        assert!(matches!(
            store
                .change_membership_role(org.id, "owner-sub", "owner-sub", Role::Member)
                .await,
            Err(Error::Conflict(_))
        ));
        add_membership(&store, org.id, "member", Role::Member).await;
        add_membership(&store, org.id, "promotee", Role::Member).await;
        add_membership(&store, org.id, "admin", Role::Admin).await;
        let changed = store
            .change_membership_role(org.id, "owner-sub", "promotee", Role::Admin)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(changed.role, Role::Admin);
        assert!(matches!(
            store
                .change_membership_role(org.id, "admin", "promotee", Role::Member)
                .await,
            Err(Error::Forbidden(_))
        ));
        assert!(store
            .remove_membership(org.id, "admin", "member")
            .await
            .unwrap());
        assert!(matches!(
            store.remove_membership(org.id, "admin", "owner-sub").await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            store
                .remove_membership(org.id, "owner-sub", "owner-sub")
                .await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn owner_can_leave_when_another_owner_remains() {
        let (_db, store) = store().await;
        let org = org(&store).await;
        add_membership(&store, org.id, "owner-2", Role::Owner).await;
        assert!(store
            .remove_membership(org.id, "owner-sub", "owner-sub")
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn invite_creation_stores_only_a_hash_and_lists_metadata() {
        let (_db, store) = store().await;
        let org = org(&store).await;
        add_membership(&store, org.id, "admin", Role::Admin).await;
        let created = store
            .create_invite(org.id, "admin", Role::Member)
            .await
            .unwrap();
        assert_eq!(created.invite.role, Role::Member);
        assert_eq!(
            created.invite.expires_at - created.invite.created_at,
            chrono::Duration::hours(168)
        );
        assert_ne!(created.invite.token_hash, created.token);
        let stored_hash: String =
            sqlx::query_scalar("SELECT token_hash FROM invites WHERE id = $1")
                .bind(created.invite.id)
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(stored_hash, created.invite.token_hash);
        let listed = store.list_invites(org.id, "admin").await.unwrap();
        let json = serde_json::to_string(&listed).unwrap();
        assert!(!json.contains(&created.token));
        assert!(!json.contains(&created.invite.token_hash));
        assert!(!format!("{listed:?}").contains(&created.token));
        assert!(matches!(
            store.create_invite(org.id, "owner-sub", Role::Owner).await,
            Err(Error::InvalidRequest(_))
        ));
        assert!(store
            .create_invite(org.id, "owner-sub", Role::Member)
            .await
            .is_ok());
        add_membership(&store, org.id, "member", Role::Member).await;
        assert!(matches!(
            store.create_invite(org.id, "member", Role::Member).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn invite_redemption_is_single_use_and_rejects_existing_members() {
        let (_db, store) = store().await;
        let org = org(&store).await;
        let created = store
            .create_invite(org.id, "owner-sub", Role::Member)
            .await
            .unwrap();
        let member = store
            .redeem_invite(&created.token, "new-sub", "new")
            .await
            .unwrap();
        assert_eq!(member.subject, "new-sub");
        assert_eq!(member.role, Role::Member);
        assert!(matches!(
            store.redeem_invite(&created.token, "new-sub", "new").await,
            Err(Error::Gone(_))
        ));
        let for_existing = store
            .create_invite(org.id, "owner-sub", Role::Admin)
            .await
            .unwrap();
        assert!(matches!(
            store
                .redeem_invite(&for_existing.token, "owner-sub", "owner")
                .await,
            Err(Error::Conflict(_))
        ));
        assert_eq!(
            store.list_memberships(org.id, "owner-sub").await.unwrap()[0].role,
            Role::Owner
        );
    }

    #[tokio::test]
    async fn expired_and_revoked_invites_cannot_be_redeemed() {
        let (_db, store) = store().await;
        let org = org(&store).await;
        let expired = store
            .create_invite(org.id, "owner-sub", Role::Member)
            .await
            .unwrap();
        sqlx::query("UPDATE invites SET expires_at = $2 WHERE id = $1")
            .bind(expired.invite.id)
            .bind(crate::domain::now() - chrono::Duration::seconds(1))
            .execute(store.pool())
            .await
            .unwrap();
        assert!(matches!(
            store
                .redeem_invite(&expired.token, "expired-sub", "expired")
                .await,
            Err(Error::Gone(_))
        ));
        let revoked = store
            .create_invite(org.id, "owner-sub", Role::Member)
            .await
            .unwrap();
        assert!(store
            .revoke_invite(org.id, "owner-sub", revoked.invite.id)
            .await
            .unwrap());
        assert!(matches!(
            store
                .redeem_invite(&revoked.token, "revoked-sub", "revoked")
                .await,
            Err(Error::InviteNotFound(_))
        ));
        assert!(store
            .list_invites(org.id, "owner-sub")
            .await
            .unwrap()
            .iter()
            .any(|invite| invite.id == revoked.invite.id && invite.revoked_at.is_some()));
    }

    #[tokio::test]
    async fn api_tokens_return_the_raw_value_once_and_list_only_metadata() {
        let (_db, store) = store().await;
        let created = store
            .create_api_token("deploy-sub", "deploy-user", "deploy")
            .await
            .unwrap();
        assert_eq!(created.token.subject, "deploy-sub");
        assert_eq!(created.token.name, "deploy");
        assert_ne!(created.token.token_hash, created.value);
        assert!(created.value.len() >= 32);
        assert!(!format!("{created:?}").contains(&created.value));
        let listed = store.list_api_tokens("deploy-sub").await.unwrap();
        assert_eq!(listed.len(), 1);
        let json = serde_json::to_string(&listed).unwrap();
        assert!(!json.contains(&created.value));
        assert!(!json.contains(&created.token.token_hash));
        assert!(!format!("{listed:?}").contains(&created.value));
        assert!(matches!(
            store
                .create_api_token("deploy-sub", "deploy-user", " ")
                .await,
            Err(Error::InvalidRequest(_))
        ));
        let duplicate_hash = sqlx::query(
            "INSERT INTO api_tokens (id, subject, username, name, token_hash, created_at)
             VALUES ($1, 'other-sub', 'other', 'other', $2, $3)",
        )
        .bind(Uuid::new_v4())
        .bind(&created.token.token_hash)
        .bind(crate::domain::now())
        .execute(store.pool())
        .await;
        assert!(duplicate_hash.is_err());
    }

    #[tokio::test]
    async fn bearer_lookup_resolves_the_owner_and_revocation_is_immediate() {
        let (db, store) = store().await;
        let org = org(&store).await;
        let created = store
            .create_api_token("owner-sub", "owner", "deploy")
            .await
            .unwrap();
        let actor = store
            .lookup_api_token(&created.token.token_hash)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(actor.subject, "owner-sub");
        assert_eq!(actor.username, "owner");
        assert_eq!(actor.memberships.len(), 1);
        assert_eq!(actor.memberships[0].org_id, org.id);
        let no_memberships = store
            .create_api_token("new-sub", "new-user", "empty")
            .await
            .unwrap();
        let actor = store
            .lookup_api_token(&no_memberships.token.token_hash)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(actor.username, "new-user");
        assert!(actor.memberships.is_empty());
        assert!(store
            .revoke_api_token("owner-sub", created.token.id)
            .await
            .unwrap());
        assert!(store
            .lookup_api_token(&created.token.token_hash)
            .await
            .unwrap()
            .is_none());
        let reopened = PostgresStore::connect(db.url()).await.unwrap();
        assert!(reopened
            .lookup_api_token(&created.token.token_hash)
            .await
            .unwrap()
            .is_none());
        assert!(!store
            .revoke_api_token("owner-sub", created.token.id)
            .await
            .unwrap());
        assert!(store
            .lookup_api_token(&no_memberships.token.token_hash)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn worker_tokens_store_only_hashes_and_revoke_authentication() {
        let (_db, store) = store().await;
        let worker = crate::domain::WorkerIdentity {
            id: Uuid::new_v4(),
            name: "builder-1".into(),
            created_at: crate::domain::now(),
            disabled_at: None,
        };
        store.create_worker(worker.clone()).await.unwrap();
        let created = store.issue_worker_token(worker.id).await.unwrap().unwrap();
        assert!(created.value.starts_with("wbw_"));
        assert_eq!(created.value.len(), 68);
        assert_ne!(created.token.token_hash, created.value);
        assert!(!format!("{created:?}").contains(&created.value));
        assert!(!format!("{created:?}").contains(&created.token.token_hash));
        let stored_hash: String =
            sqlx::query_scalar("SELECT token_hash FROM worker_tokens WHERE id=$1")
                .bind(created.token.id)
                .fetch_one(store.pool())
                .await
                .unwrap();
        assert_eq!(stored_hash, crate::auth::hash_session_token(&created.value));
        assert_eq!(
            store
                .authenticate_worker_token(&created.value)
                .await
                .unwrap()
                .unwrap()
                .id,
            worker.id
        );
        let records = store.list_workers().await.unwrap();
        let json = serde_json::to_string(&records).unwrap();
        assert!(json.contains(&created.token.id.to_string()));
        assert!(!json.contains(&created.value));
        assert!(!json.contains(&created.token.token_hash));

        assert!(store
            .revoke_worker_token(worker.id, created.token.id)
            .await
            .unwrap());
        assert!(store
            .authenticate_worker_token(&created.value)
            .await
            .unwrap()
            .is_none());
        assert!(!store
            .revoke_worker_token(worker.id, created.token.id)
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn duplicate_worker_names_return_conflict() {
        let (_db, store) = store().await;
        let worker = crate::domain::WorkerIdentity {
            id: Uuid::new_v4(),
            name: "builder-duplicate".into(),
            created_at: crate::domain::now(),
            disabled_at: None,
        };
        store.create_worker(worker.clone()).await.unwrap();
        let duplicate = crate::domain::WorkerIdentity {
            id: Uuid::new_v4(),
            ..worker
        };
        assert!(matches!(
            store.create_worker(duplicate).await,
            Err(Error::Conflict(_))
        ));
    }
}
