use super::*;
use crate::domain::{Membership, Org, Role};

impl PostgresStore {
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

    pub(super) async fn list_orgs(&self, subject: &str) -> Result<Vec<Org>> {
        let rows = sqlx::query(
            "SELECT o.id, o.slug, o.name, o.created_by, o.created_at, o.updated_at, o.deleted_at
             FROM orgs o JOIN memberships m ON m.org_id = o.id
             WHERE m.subject = $1 AND o.deleted_at IS NULL ORDER BY o.created_at DESC, o.id",
        )
        .bind(subject)
        .fetch_all(&self.pool)
        .await
        .map_err(db_err)?;
        rows.iter().map(map_org).collect()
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
        if org_has_live_projects_placeholder(&mut tx, id).await? {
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

async fn require_org_role(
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

/// This global check is temporary until projects gain an `org_id` column.
async fn org_has_live_projects_placeholder(
    tx: &mut Transaction<'_, Postgres>,
    _org_id: Uuid,
) -> Result<bool> {
    // Keep deletion blocked while project ownership cannot be checked per org.
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM projects WHERE deleted_at IS NULL)")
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
            vec![second.clone()]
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
        let project = Project::new("unassigned", "Unassigned", "file:///repo.git");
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
}
