#[cfg(test)]
mod tests {
    use super::super::*;

    #[tokio::test]
    async fn tenancy_schema_creates_all_tables_and_bumps_version() {
        let db = crate::test_support::TestDatabase::start().await;
        let store = PostgresStore::connect(db.url()).await.unwrap();
        let rows = sqlx::query_scalar::<_, String>(
            "SELECT table_name FROM information_schema.tables\n             WHERE table_schema = 'public' AND table_name = ANY($1)",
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
}
