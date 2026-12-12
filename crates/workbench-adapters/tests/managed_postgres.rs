use sqlx::AssertSqlSafe;
use std::sync::Arc;
use uuid::Uuid;
use workbench_adapters::{ManagedPostgresProvisioner, PostgresAdminConfig};
use workbench_core::{
    DeploymentIdentity, PostgresStore, SecretEncryptionKey, ServiceDeclaration, ServiceKind,
    ServiceProvisioner, Store,
};

struct ManagedObjectsCleanup {
    admin_url: String,
    bindings: Vec<(Uuid, Uuid, Option<Uuid>, String)>,
}

impl ManagedObjectsCleanup {
    fn new(admin_url: &str) -> Self {
        Self {
            admin_url: admin_url.to_owned(),
            bindings: Vec::new(),
        }
    }

    fn add_binding(
        &mut self,
        org_id: Uuid,
        project_id: Uuid,
        attempt_id: Option<Uuid>,
        name: &str,
    ) {
        self.bindings
            .push((org_id, project_id, attempt_id, name.to_owned()));
    }
}

impl Drop for ManagedObjectsCleanup {
    fn drop(&mut self) {
        let admin_url = self.admin_url.clone();
        let bindings = self.bindings.clone();
        let _ = std::thread::spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            runtime.block_on(async move {
                let Ok(admin) = sqlx::PgPool::connect(&admin_url).await else {
                    return;
                };
                for (org_id, project_id, attempt_id, name) in bindings {
                    let binding_id: Option<Uuid> = sqlx::query_scalar(
                        "SELECT id FROM managed_service_bindings WHERE org_id = $1 AND project_id = $2 AND environment = $3 AND attempt_id IS NOT DISTINCT FROM $4 AND name = $5 AND kind = 'postgres'",
                    )
                    .bind(org_id)
                    .bind(project_id)
                    .bind(if attempt_id.is_some() { "preview" } else { "production" })
                    .bind(attempt_id)
                    .bind(name)
                    .fetch_optional(&admin)
                    .await
                    .unwrap_or(None);
                    if let Some(binding_id) = binding_id {
                        let suffix = binding_id.simple().to_string();
                        let database = format!("wb_db_{suffix}");
                        let role = format!("wb_role_{suffix}");
                        let _ = sqlx::raw_sql(AssertSqlSafe(format!("ALTER ROLE \"{role}\" NOLOGIN")))
                            .execute(&admin)
                            .await;
                        let _ = sqlx::query(
                            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = $1 AND pid <> pg_backend_pid()",
                        )
                        .bind(&database)
                        .execute(&admin)
                        .await;
                        let _ = sqlx::raw_sql(AssertSqlSafe(format!("DROP DATABASE IF EXISTS \"{database}\" WITH (FORCE)")))
                            .execute(&admin)
                            .await;
                        let _ = sqlx::raw_sql(AssertSqlSafe(format!("DROP ROLE IF EXISTS \"{role}\"")))
                            .execute(&admin)
                            .await;
                        let _ = sqlx::query("DELETE FROM managed_service_bindings WHERE id = $1")
                            .bind(binding_id)
                            .execute(&admin)
                            .await;
                    }
                }
                admin.close().await;
            });
        })
        .join();
    }
}

#[tokio::test]
async fn local_postgres_provisions_reuses_isolates_and_removes_bindings() {
    let test_db = workbench_core::test_support::TestDatabase::start().await;
    let admin_url = test_db.url();
    let admin = sqlx::PgPool::connect(admin_url).await.unwrap();
    let permissions: (bool, bool, bool) = sqlx::query_as(
        "SELECT rolsuper, rolcreaterole, rolcreatedb FROM pg_roles WHERE rolname = current_user",
    )
    .fetch_one(&admin)
    .await
    .unwrap();
    assert!(
        permissions.0,
        "managed Postgres integration requires a superuser test role; current role has rolsuper=false"
    );

    let store = PostgresStore::connect(admin_url).await.unwrap();
    let org_id = Uuid::new_v4();
    let project_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO orgs (id, slug, name, created_by, created_at, updated_at) VALUES ($1, $2, 'Adapter test', 'test', now(), now())",
    )
    .bind(org_id)
    .bind(format!("pg-adapter-{}", Uuid::new_v4().simple()))
    .execute(&admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO projects (id, org_id, slug, name, repository_url, repository_origin, url, created_at, updated_at) VALUES ($1, $2, $3, 'Adapter test', 'file:///test', 'managed', '/apps/test/', now(), now())",
    )
    .bind(project_id)
    .bind(org_id)
    .bind(format!("pg-adapter-{}", Uuid::new_v4().simple()))
    .execute(&admin)
    .await
    .unwrap();

    let key = SecretEncryptionKey::from_base64(&base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        [42; 32],
    ))
    .unwrap();
    let store: Arc<dyn Store> = Arc::new(store.with_secret_encryption_key(key));
    let config = PostgresAdminConfig::from_lookup(Some(admin_url))
        .unwrap()
        .unwrap();
    let provisioner = ManagedPostgresProvisioner::new(config, store.clone());
    let production = DeploymentIdentity::Production { org_id, project_id };
    let preview = DeploymentIdentity::Preview {
        org_id,
        project_id,
        attempt_id: Uuid::new_v4(),
    };
    let mut cleanup = ManagedObjectsCleanup::new(admin_url);
    cleanup.add_binding(org_id, project_id, None, "database");
    if let DeploymentIdentity::Preview { attempt_id, .. } = &preview {
        cleanup.add_binding(org_id, project_id, Some(*attempt_id), "database");
    }
    let service = ServiceDeclaration {
        name: "database".into(),
        kind: ServiceKind::Postgres,
    };

    let first = provisioner
        .provision(&production, std::slice::from_ref(&service))
        .await
        .unwrap();
    let retry = provisioner
        .provision(&production, std::slice::from_ref(&service))
        .await
        .unwrap();
    assert_eq!(first, retry);
    let preview_binding = provisioner
        .provision(&preview, std::slice::from_ref(&service))
        .await
        .unwrap();
    assert_ne!(
        first.resources[0].resource_id,
        preview_binding.resources[0].resource_id
    );
    assert_ne!(first.bindings[0].value, preview_binding.bindings[0].value);

    let production_url = &first.bindings[0].value;
    let production_connection = sqlx::PgPool::connect(production_url).await.unwrap();
    let role_limits: (bool, bool, bool) = sqlx::query_as(
        "SELECT rolsuper, rolcreaterole, rolcreatedb FROM pg_roles WHERE rolname = current_user",
    )
    .fetch_one(&production_connection)
    .await
    .unwrap();
    assert_eq!(role_limits, (false, false, false));
    let role_attributes: (bool, bool) = sqlx::query_as(
        "SELECT rolreplication, rolbypassrls FROM pg_roles WHERE rolname = current_user",
    )
    .fetch_one(&production_connection)
    .await
    .unwrap();
    assert_eq!(role_attributes, (false, false));
    production_connection.close().await;

    let public_connect: bool =
        sqlx::query_scalar("SELECT has_database_privilege('public', $1, 'CONNECT')")
            .bind(&first.resources[0].resource_id)
            .fetch_one(&admin)
            .await
            .unwrap();
    assert!(
        !public_connect,
        "PUBLIC must not have CONNECT on a managed database"
    );

    let preview_db = &preview_binding.resources[0].resource_id;
    let production_role: String = sqlx::query_scalar(
        "SELECT r.rolname FROM pg_database d JOIN pg_roles r ON r.oid = d.datdba WHERE d.datname = $1",
    )
    .bind(&first.resources[0].resource_id)
    .fetch_one(&admin)
    .await
    .unwrap();
    let can_cross: bool = sqlx::query_scalar("SELECT has_database_privilege($1, $2, 'CONNECT')")
        .bind(&production_role)
        .bind(preview_db)
        .fetch_one(&admin)
        .await
        .unwrap();
    assert!(!can_cross);
    let mut cross_database_url = url::Url::parse(production_url).unwrap();
    cross_database_url.set_path(&format!("/{preview_db}"));
    assert!(sqlx::PgPool::connect(cross_database_url.as_str())
        .await
        .is_err());

    let preview_role: String = sqlx::query_scalar(
        "SELECT r.rolname FROM pg_database d JOIN pg_roles r ON r.oid = d.datdba WHERE d.datname = $1",
    )
    .bind(preview_db)
    .fetch_one(&admin)
    .await
    .unwrap();

    provisioner
        .deprovision(&production, std::slice::from_ref(&service))
        .await
        .unwrap();
    provisioner
        .deprovision(&preview, std::slice::from_ref(&service))
        .await
        .unwrap();
    let remaining: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pg_database WHERE datname IN ($1, $2)")
            .bind(&first.resources[0].resource_id)
            .bind(preview_db)
            .fetch_one(&admin)
            .await
            .unwrap();
    assert_eq!(remaining, 0);
    let remaining_roles: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pg_roles WHERE rolname IN ($1, $2)")
            .bind(&production_role)
            .bind(&preview_role)
            .fetch_one(&admin)
            .await
            .unwrap();
    assert_eq!(remaining_roles, 0);
    drop(cleanup);
    admin.close().await;
}
