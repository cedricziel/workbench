use async_trait::async_trait;
use sqlx::postgres::PgPoolOptions;
use sqlx::{AssertSqlSafe, PgPool};
use std::sync::Arc;
use uuid::Uuid;
use workbench_core::{
    DeploymentIdentity, Error, ProvisionedResource, ProvisionedServices,
    RuntimeEnvironmentVariable, SecretValue, ServiceDeclaration, ServiceKind, ServiceProvisioner,
    Store,
};

const ADMIN_URL_ENV: &str = "WORKBENCH_MANAGED_SERVICES_POSTGRES_ADMIN_URL";

#[derive(Clone)]
pub struct PostgresAdminConfig {
    admin_url: url::Url,
}

impl PostgresAdminConfig {
    pub fn from_lookup(value: Option<&str>) -> workbench_core::Result<Option<Self>> {
        value
            .filter(|value| !value.trim().is_empty())
            .map(|value| {
                let admin_url = url::Url::parse(value)
                    .map_err(|_| Error::Config(format!("{ADMIN_URL_ENV} is invalid")))?;
                if admin_url.scheme() != "postgres" && admin_url.scheme() != "postgresql" {
                    return Err(Error::Config(format!(
                        "{ADMIN_URL_ENV} must use PostgreSQL"
                    )));
                }
                if admin_url.host_str().is_none() {
                    return Err(Error::Config(format!(
                        "{ADMIN_URL_ENV} must include a host"
                    )));
                }
                Ok(Self { admin_url })
            })
            .transpose()
    }

    pub fn from_env() -> workbench_core::Result<Option<Self>> {
        match std::env::var(ADMIN_URL_ENV) {
            Ok(value) => Self::from_lookup(Some(&value)),
            Err(std::env::VarError::NotPresent) => Ok(None),
            Err(std::env::VarError::NotUnicode(_)) => {
                Err(Error::Config(format!("{ADMIN_URL_ENV} is invalid")))
            }
        }
    }

    pub fn is_configured(&self) -> bool {
        true
    }

    fn connection_string(&self) -> String {
        self.admin_url.as_str().to_owned()
    }

    fn endpoint(&self) -> (String, u16) {
        (
            self.admin_url
                .host_str()
                .expect("validated host")
                .to_owned(),
            self.admin_url.port().unwrap_or(5432),
        )
    }

    fn app_connection_url(
        &self,
        database: &str,
        role: &str,
        password: &str,
    ) -> workbench_core::Result<url::Url> {
        let mut connection =
            url::Url::parse("postgres://localhost/").expect("static PostgreSQL URL is valid");
        connection
            .set_scheme(self.admin_url.scheme())
            .map_err(|_| Error::Store("managed Postgres binding URL could not be built".into()))?;
        connection
            .set_host(self.admin_url.host_str())
            .map_err(|_| Error::Store("managed Postgres binding URL could not be built".into()))?;
        connection
            .set_port(Some(self.admin_url.port().unwrap_or(5432)))
            .map_err(|_| Error::Store("managed Postgres binding URL could not be built".into()))?;
        connection.set_path(&format!("/{database}"));
        connection
            .set_username(role)
            .map_err(|_| Error::Store("managed Postgres binding URL could not be built".into()))?;
        connection
            .set_password(Some(password))
            .map_err(|_| Error::Store("managed Postgres binding URL could not be built".into()))?;
        if let Some(sslmode) = self
            .admin_url
            .query_pairs()
            .find_map(|(name, value)| (name == "sslmode").then(|| value.into_owned()))
        {
            connection
                .query_pairs_mut()
                .append_pair("sslmode", &sslmode);
        }
        Ok(connection)
    }
}

impl std::fmt::Debug for PostgresAdminConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PostgresAdminConfig")
            .field("admin_url", &"[REDACTED]")
            .finish()
    }
}

#[async_trait]
pub trait PostgresAdminClient: Send + Sync {
    async fn provision_database(
        &self,
        database: &str,
        role: &str,
        password: &str,
    ) -> workbench_core::Result<()>;
    async fn deprovision_database(&self, database: &str, role: &str) -> workbench_core::Result<()>;
}

#[async_trait]
trait BindingStore: Send + Sync {
    async fn get(
        &self,
        identity: &DeploymentIdentity,
        name: &str,
    ) -> workbench_core::Result<Option<workbench_core::store::ManagedPostgresBinding>>;
    async fn prepare(
        &self,
        identity: &DeploymentIdentity,
        name: &str,
        proposed_id: Uuid,
        credential: SecretValue,
    ) -> workbench_core::Result<workbench_core::store::ManagedPostgresBinding>;
    async fn mark_ready(
        &self,
        identity: &DeploymentIdentity,
        name: &str,
        resource_id: &str,
        host: &str,
        port: u16,
    ) -> workbench_core::Result<()>;
    async fn delete(&self, identity: &DeploymentIdentity, name: &str)
        -> workbench_core::Result<()>;
}

struct StoreBindingStore(Arc<dyn Store>);

#[async_trait]
impl BindingStore for StoreBindingStore {
    async fn get(
        &self,
        identity: &DeploymentIdentity,
        name: &str,
    ) -> workbench_core::Result<Option<workbench_core::store::ManagedPostgresBinding>> {
        self.0.get_managed_postgres_binding(identity, name).await
    }

    async fn prepare(
        &self,
        identity: &DeploymentIdentity,
        name: &str,
        proposed_id: Uuid,
        credential: SecretValue,
    ) -> workbench_core::Result<workbench_core::store::ManagedPostgresBinding> {
        self.0
            .prepare_managed_postgres_binding(identity, name, proposed_id, credential)
            .await
    }

    async fn mark_ready(
        &self,
        identity: &DeploymentIdentity,
        name: &str,
        resource_id: &str,
        host: &str,
        port: u16,
    ) -> workbench_core::Result<()> {
        self.0
            .mark_managed_postgres_binding_ready(identity, name, resource_id, host, port)
            .await
    }

    async fn delete(
        &self,
        identity: &DeploymentIdentity,
        name: &str,
    ) -> workbench_core::Result<()> {
        self.0.delete_managed_postgres_binding(identity, name).await
    }
}

struct SqlxPostgresAdmin {
    pool: PgPool,
}

impl SqlxPostgresAdmin {
    fn new(config: &PostgresAdminConfig) -> Self {
        Self {
            pool: PgPoolOptions::new()
                .max_connections(4)
                .connect_lazy(&config.connection_string())
                .expect("a parsed postgres URL is valid for sqlx"),
        }
    }

    async fn role_exists(&self, role: &str) -> workbench_core::Result<bool> {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = $1)")
            .bind(role)
            .fetch_one(&self.pool)
            .await
            .map_err(|error| admin_error("check role", &error))
    }

    async fn database_exists(&self, database: &str) -> workbench_core::Result<bool> {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)")
            .bind(database)
            .fetch_one(&self.pool)
            .await
            .map_err(|error| admin_error("check database", &error))
    }

    async fn require_superuser(&self) -> workbench_core::Result<()> {
        let is_superuser: bool =
            sqlx::query_scalar("SELECT rolsuper FROM pg_roles WHERE rolname = current_user")
                .fetch_one(&self.pool)
                .await
                .map_err(|error| admin_error("check superuser", &error))?;
        if !is_superuser {
            return Err(Error::Store(
                "managed Postgres requires a superuser admin connection".into(),
            ));
        }
        Ok(())
    }
}

fn admin_error(step: &str, error: &sqlx::Error) -> Error {
    let code = error
        .as_database_error()
        .and_then(|database_error| database_error.code())
        .map(|code| code.into_owned())
        .unwrap_or_else(|| "unknown".to_owned());
    Error::Store(format!("managed Postgres {step} failed (SQLSTATE {code})"))
}

#[async_trait]
impl PostgresAdminClient for SqlxPostgresAdmin {
    async fn provision_database(
        &self,
        database: &str,
        role: &str,
        password: &str,
    ) -> workbench_core::Result<()> {
        self.require_superuser().await?;
        if !self.role_exists(role).await? {
            let statement: String = sqlx::query_scalar(
                "SELECT format('CREATE ROLE %I LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOREPLICATION NOBYPASSRLS PASSWORD %L', $1, $2)",
            )
            .bind(role)
            .bind(password)
            .fetch_one(&self.pool)
            .await
            .map_err(|error| admin_error("build role statement", &error))?;
            sqlx::raw_sql(AssertSqlSafe(statement))
                .execute(&self.pool)
                .await
                .map_err(|error| admin_error("create role", &error))?;
        }
        if !self.database_exists(database).await? {
            let statement = format!(
                "CREATE DATABASE {} OWNER {}",
                quote_identifier(database),
                quote_identifier(role)
            );
            sqlx::raw_sql(AssertSqlSafe(statement))
                .execute(&self.pool)
                .await
                .map_err(|error| admin_error("create database", &error))?;
        }
        let revoke = format!(
            "REVOKE CONNECT ON DATABASE {} FROM PUBLIC",
            quote_identifier(database)
        );
        sqlx::raw_sql(AssertSqlSafe(revoke))
            .execute(&self.pool)
            .await
            .map_err(|error| admin_error("revoke public connect", &error))?;
        let grant = format!(
            "GRANT CONNECT ON DATABASE {} TO {}",
            quote_identifier(database),
            quote_identifier(role)
        );
        sqlx::raw_sql(AssertSqlSafe(grant))
            .execute(&self.pool)
            .await
            .map_err(|error| admin_error("grant role connect", &error))?;
        let public_connect: bool =
            sqlx::query_scalar("SELECT has_database_privilege('public', $1, 'CONNECT')")
                .bind(database)
                .fetch_one(&self.pool)
                .await
                .map_err(|error| admin_error("verify public connect", &error))?;
        if public_connect {
            return Err(Error::Store(
                "managed Postgres revoke public connect failed (PUBLIC still has CONNECT)".into(),
            ));
        }
        Ok(())
    }

    async fn deprovision_database(&self, database: &str, role: &str) -> workbench_core::Result<()> {
        self.require_superuser().await?;
        if self.role_exists(role).await? {
            let statement = format!("ALTER ROLE {} NOLOGIN", quote_identifier(role));
            sqlx::raw_sql(AssertSqlSafe(statement))
                .execute(&self.pool)
                .await
                .map_err(|error| admin_error("disable role login", &error))?;
        }
        let terminate = sqlx::query(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = $1 AND pid <> pg_backend_pid()",
        )
        .bind(database)
        .execute(&self.pool)
        .await;
        terminate.map_err(|error| admin_error("terminate database connections", &error))?;
        if self.database_exists(database).await? {
            let statement = format!("DROP DATABASE {} WITH (FORCE)", quote_identifier(database));
            sqlx::raw_sql(AssertSqlSafe(statement))
                .execute(&self.pool)
                .await
                .map_err(|error| admin_error("drop database", &error))?;
        }
        if self.role_exists(role).await? {
            let statement = format!("DROP ROLE {}", quote_identifier(role));
            sqlx::raw_sql(AssertSqlSafe(statement))
                .execute(&self.pool)
                .await
                .map_err(|error| admin_error("drop role", &error))?;
        }
        Ok(())
    }
}

fn quote_identifier(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

fn generated_password() -> workbench_core::Result<String> {
    let mut bytes = [0_u8; 48];
    getrandom::fill(&mut bytes).map_err(|_| Error::Store("credential generation failed".into()))?;
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        write!(&mut encoded, "{byte:02x}").expect("writing to String cannot fail");
    }
    Ok(encoded)
}

pub struct ManagedPostgresProvisioner {
    config: PostgresAdminConfig,
    admin: Arc<dyn PostgresAdminClient>,
    store: Arc<dyn BindingStore>,
}

impl ManagedPostgresProvisioner {
    pub fn new(config: PostgresAdminConfig, store: Arc<dyn Store>) -> Self {
        Self {
            admin: Arc::new(SqlxPostgresAdmin::new(&config)),
            config,
            store: Arc::new(StoreBindingStore(store)),
        }
    }

    #[cfg(test)]
    fn with_admin_client(
        config: PostgresAdminConfig,
        store: Arc<dyn BindingStore>,
        admin: Arc<dyn PostgresAdminClient>,
    ) -> Self {
        Self {
            config,
            admin,
            store,
        }
    }

    async fn provision_one(
        &self,
        identity: &DeploymentIdentity,
        service: &ServiceDeclaration,
    ) -> workbench_core::Result<(ProvisionedResource, RuntimeEnvironmentVariable)> {
        let binding = self
            .store
            .prepare(
                identity,
                &service.name,
                Uuid::new_v4(),
                SecretValue::new(generated_password()?),
            )
            .await?;
        let suffix = binding.id.simple().to_string();
        let database = format!("wb_db_{suffix}");
        let role = format!("wb_role_{suffix}");
        self.admin
            .provision_database(&database, &role, binding.credential.expose())
            .await?;
        let (host, port) = self.config.endpoint();
        self.store
            .mark_ready(identity, &service.name, &database, &host, port)
            .await?;
        let connection =
            self.config
                .app_connection_url(&database, &role, binding.credential.expose())?;
        Ok((
            ProvisionedResource {
                service_name: service.name.clone(),
                resource_id: database,
                host,
                port,
            },
            RuntimeEnvironmentVariable {
                name: format!(
                    "WORKBENCH_SERVICE_{}_DATABASE_URL",
                    service.name.to_ascii_uppercase().replace('-', "_")
                ),
                value: connection.to_string(),
            },
        ))
    }
}

#[async_trait]
impl ServiceProvisioner for ManagedPostgresProvisioner {
    async fn provision(
        &self,
        identity: &DeploymentIdentity,
        services: &[ServiceDeclaration],
    ) -> workbench_core::Result<ProvisionedServices> {
        let mut result = ProvisionedServices {
            bindings: Vec::new(),
            resources: Vec::new(),
        };
        for service in services {
            if service.kind != ServiceKind::Postgres {
                continue;
            }
            let (resource, binding) = self.provision_one(identity, service).await?;
            result.resources.push(resource);
            result.bindings.push(binding);
        }
        Ok(result)
    }

    async fn deprovision(
        &self,
        identity: &DeploymentIdentity,
        services: &[ServiceDeclaration],
    ) -> workbench_core::Result<()> {
        for service in services {
            if service.kind != ServiceKind::Postgres {
                continue;
            }
            let Some(binding) = self.store.get(identity, &service.name).await? else {
                continue;
            };
            let suffix = binding.id.simple().to_string();
            self.admin
                .deprovision_database(&format!("wb_db_{suffix}"), &format!("wb_role_{suffix}"))
                .await?;
            self.store.delete(identity, &service.name).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        generated_password, quote_identifier, BindingStore, ManagedPostgresProvisioner,
        PostgresAdminClient, PostgresAdminConfig,
    };
    use async_trait::async_trait;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use uuid::Uuid;
    use workbench_core::{
        DeploymentIdentity, SecretValue, ServiceDeclaration, ServiceKind, ServiceProvisioner,
    };

    #[test]
    fn generated_password_has_at_least_32_bytes_of_entropy() {
        let first = generated_password().unwrap();
        let second = generated_password().unwrap();
        assert_eq!(first.len(), 96);
        assert_ne!(first, second);
    }

    #[test]
    fn identifiers_are_quoted_and_admin_urls_are_redacted() {
        assert_eq!(quote_identifier("a\"b"), "\"a\"\"b\"");
        let config =
            PostgresAdminConfig::from_lookup(Some("postgres://admin:secret@localhost/postgres"))
                .unwrap()
                .unwrap();
        assert!(!format!("{config:?}").contains("secret"));
    }

    #[test]
    fn app_url_does_not_copy_admin_credentials_or_query_options() {
        let config = PostgresAdminConfig::from_lookup(Some(
            "postgres://admin:admin-secret@localhost/postgres?user=query-admin&password=query-secret&options=-c%20role%3Dadmin&sslcert=%2Fadmin.crt&sslmode=require",
        ))
        .unwrap()
        .unwrap();
        let app_url = config
            .app_connection_url("wb_db_test", "wb_role_test", "app secret/@")
            .unwrap()
            .to_string();

        assert!(app_url
            .starts_with("postgres://wb_role_test:app%20secret%2F%40@localhost:5432/wb_db_test"));
        assert!(app_url.ends_with("?sslmode=require"));
        for forbidden in [
            "admin-secret",
            "query-admin",
            "query-secret",
            "options",
            "sslcert",
        ] {
            assert!(!app_url.contains(forbidden), "app URL contains {forbidden}");
        }
    }

    #[derive(Default)]
    struct FakeAdmin {
        resources: Mutex<HashMap<(String, String), String>>,
        fail_after_create: Mutex<bool>,
    }

    impl FakeAdmin {
        fn failing_after_create_once() -> Self {
            Self {
                resources: Mutex::default(),
                fail_after_create: Mutex::new(true),
            }
        }
    }

    #[async_trait::async_trait]
    impl PostgresAdminClient for FakeAdmin {
        async fn provision_database(
            &self,
            database: &str,
            role: &str,
            password: &str,
        ) -> workbench_core::Result<()> {
            let key = (database.to_owned(), role.to_owned());
            let mut resources = self.resources.lock().unwrap();
            if let Some(existing) = resources.get(&key) {
                if existing != password {
                    return Err(workbench_core::Error::Store(
                        "fake managed resource conflict".into(),
                    ));
                }
            } else {
                resources.insert(key, password.to_owned());
            }
            let mut fail_after_create = self.fail_after_create.lock().unwrap();
            if *fail_after_create {
                *fail_after_create = false;
                return Err(workbench_core::Error::Store(
                    "fake managed resource failed after create".into(),
                ));
            }
            Ok(())
        }

        async fn deprovision_database(
            &self,
            database: &str,
            role: &str,
        ) -> workbench_core::Result<()> {
            self.resources
                .lock()
                .unwrap()
                .remove(&(database.to_owned(), role.to_owned()));
            Ok(())
        }
    }

    #[derive(Clone)]
    struct Stored {
        id: Uuid,
        credential: String,
        resource_id: Option<String>,
        host: Option<String>,
        port: Option<u16>,
    }

    #[derive(Default)]
    struct FakeBindings(Mutex<HashMap<(DeploymentIdentity, String), Stored>>);

    #[async_trait]
    impl BindingStore for FakeBindings {
        async fn get(
            &self,
            identity: &DeploymentIdentity,
            name: &str,
        ) -> workbench_core::Result<Option<workbench_core::store::ManagedPostgresBinding>> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .get(&(identity.clone(), name.to_owned()))
                .map(binding))
        }

        async fn prepare(
            &self,
            identity: &DeploymentIdentity,
            name: &str,
            proposed_id: Uuid,
            credential: SecretValue,
        ) -> workbench_core::Result<workbench_core::store::ManagedPostgresBinding> {
            let mut bindings = self.0.lock().unwrap();
            let stored = bindings
                .entry((identity.clone(), name.to_owned()))
                .or_insert_with(|| Stored {
                    id: proposed_id,
                    credential: credential.expose().to_owned(),
                    resource_id: None,
                    host: None,
                    port: None,
                });
            Ok(binding(stored))
        }

        async fn mark_ready(
            &self,
            identity: &DeploymentIdentity,
            name: &str,
            resource_id: &str,
            host: &str,
            port: u16,
        ) -> workbench_core::Result<()> {
            let mut bindings = self.0.lock().unwrap();
            let stored = bindings
                .get_mut(&(identity.clone(), name.to_owned()))
                .ok_or_else(|| workbench_core::Error::Store("fake binding missing".into()))?;
            stored.resource_id = Some(resource_id.to_owned());
            stored.host = Some(host.to_owned());
            stored.port = Some(port);
            Ok(())
        }

        async fn delete(
            &self,
            identity: &DeploymentIdentity,
            name: &str,
        ) -> workbench_core::Result<()> {
            self.0
                .lock()
                .unwrap()
                .remove(&(identity.clone(), name.to_owned()));
            Ok(())
        }
    }

    fn binding(stored: &Stored) -> workbench_core::store::ManagedPostgresBinding {
        workbench_core::store::ManagedPostgresBinding {
            id: stored.id,
            resource_id: stored.resource_id.clone(),
            host: stored.host.clone(),
            port: stored.port,
            credential: SecretValue::new(stored.credential.clone()),
        }
    }

    #[tokio::test]
    async fn fake_clients_cover_provision_retry_and_cleanup() {
        let config =
            PostgresAdminConfig::from_lookup(Some("postgres://admin:secret@localhost/postgres"))
                .unwrap()
                .unwrap();
        let store = Arc::new(FakeBindings::default());
        let admin = Arc::new(FakeAdmin::default());
        let provisioner =
            ManagedPostgresProvisioner::with_admin_client(config, store.clone(), admin.clone());
        let identity = DeploymentIdentity::Production {
            org_id: Uuid::from_u128(1),
            project_id: Uuid::from_u128(2),
        };
        let services = [ServiceDeclaration {
            name: "database".into(),
            kind: ServiceKind::Postgres,
        }];
        let first = provisioner.provision(&identity, &services).await.unwrap();
        let retry = provisioner.provision(&identity, &services).await.unwrap();
        assert_eq!(first, retry);
        assert_eq!(admin.resources.lock().unwrap().len(), 1);
        assert_eq!(store.0.lock().unwrap().len(), 1);

        provisioner.deprovision(&identity, &services).await.unwrap();
        assert!(admin.resources.lock().unwrap().is_empty());
        assert!(store.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn retry_after_partial_provision_reuses_binding_and_credential() {
        let config =
            PostgresAdminConfig::from_lookup(Some("postgres://admin:secret@localhost/postgres"))
                .unwrap()
                .unwrap();
        let store = Arc::new(FakeBindings::default());
        let admin = Arc::new(FakeAdmin::failing_after_create_once());
        let provisioner =
            ManagedPostgresProvisioner::with_admin_client(config, store.clone(), admin.clone());
        let identity = DeploymentIdentity::Production {
            org_id: Uuid::from_u128(3),
            project_id: Uuid::from_u128(4),
        };
        let services = [ServiceDeclaration {
            name: "database".into(),
            kind: ServiceKind::Postgres,
        }];

        assert!(provisioner.provision(&identity, &services).await.is_err());
        let binding_after_failure = store
            .0
            .lock()
            .unwrap()
            .get(&(identity.clone(), "database".into()))
            .unwrap()
            .clone();
        assert!(binding_after_failure.resource_id.is_none());
        assert_eq!(admin.resources.lock().unwrap().len(), 1);

        let retry = provisioner.provision(&identity, &services).await.unwrap();
        let binding_after_retry = store
            .0
            .lock()
            .unwrap()
            .get(&(identity, "database".into()))
            .unwrap()
            .clone();
        assert_eq!(binding_after_retry.id, binding_after_failure.id);
        assert_eq!(
            binding_after_retry.credential,
            binding_after_failure.credential
        );
        assert_eq!(
            admin.resources.lock().unwrap().values().next().unwrap(),
            &binding_after_failure.credential
        );
        assert_eq!(retry.resources.len(), 1);
    }
}
