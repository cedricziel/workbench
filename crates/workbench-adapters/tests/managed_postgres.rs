use std::sync::Arc;
use uuid::Uuid;
use workbench_adapters::{ManagedPostgresProvisioner, PostgresAdminConfig};
use workbench_core::{
    DeploymentIdentity, PostgresStore, SecretEncryptionKey, ServiceDeclaration, ServiceKind,
    ServiceProvisioner, Store,
};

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
    if !permissions.0 && !(permissions.1 && permissions.2) {
        println!("skipping managed Postgres integration: test role needs SUPERUSER or CREATEROLE and CREATEDB");
        return;
    }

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
        attempt_id: Uuid::new_v4().into(),
    };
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
    production_connection.close().await;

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
    admin.close().await;
}
