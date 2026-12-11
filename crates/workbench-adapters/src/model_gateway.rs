use async_trait::async_trait;
use chrono::Utc;
use serde_json::Value;
use std::sync::Arc;
use workbench_core::{domain::ModelUsage, AttemptScope, Error, ModelGateway, Result, Store};

pub struct OpenAiCompatibleGateway {
    client: reqwest::Client,
    base_url: String,
    provider: String,
    model: String,
    api_key: String,
    ledger: Arc<dyn GatewayLedger>,
}

#[async_trait]
trait GatewayLedger: Send + Sync {
    async fn reserve(&self, attempt_id: uuid::Uuid, tokens: i64) -> Result<bool>;
    async fn release(&self, attempt_id: uuid::Uuid, tokens: i64) -> Result<bool>;
    async fn record(&self, usage: ModelUsage) -> Result<bool>;
}

struct StoreGatewayLedger(Arc<dyn Store>);

#[async_trait]
impl GatewayLedger for StoreGatewayLedger {
    async fn reserve(&self, attempt_id: uuid::Uuid, tokens: i64) -> Result<bool> {
        self.0.reserve_model_tokens(attempt_id, tokens).await
    }
    async fn release(&self, attempt_id: uuid::Uuid, tokens: i64) -> Result<bool> {
        self.0.release_model_tokens(attempt_id, tokens).await
    }
    async fn record(&self, usage: ModelUsage) -> Result<bool> {
        self.0.record_model_usage(usage).await
    }
}

impl OpenAiCompatibleGateway {
    pub fn new(
        base_url: impl Into<String>,
        provider: impl Into<String>,
        model: impl Into<String>,
        api_key: impl Into<String>,
        timeout: std::time::Duration,
        store: Arc<dyn Store>,
    ) -> Result<Self> {
        crate::crypto::install_provider();
        Self::with_ledger(
            base_url,
            provider,
            model,
            api_key,
            timeout,
            Arc::new(StoreGatewayLedger(store)),
        )
    }

    fn with_ledger(
        base_url: impl Into<String>,
        provider: impl Into<String>,
        model: impl Into<String>,
        api_key: impl Into<String>,
        timeout: std::time::Duration,
        ledger: Arc<dyn GatewayLedger>,
    ) -> Result<Self> {
        crate::crypto::install_provider();
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|_| Error::Config("could not build model gateway client".into()))?;
        Ok(Self {
            client,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            provider: provider.into(),
            model: model.into(),
            api_key: api_key.into(),
            ledger,
        })
    }
}

#[async_trait]
impl ModelGateway for OpenAiCompatibleGateway {
    async fn complete(
        &self,
        scope: AttemptScope,
        max_tokens: i64,
        mut request: Value,
    ) -> Result<Value> {
        if max_tokens <= 0 {
            return Err(Error::InvalidRequest("max_tokens must be positive".into()));
        }
        let object = request
            .as_object_mut()
            .ok_or_else(|| Error::InvalidRequest("request must be an object".into()))?;
        let supplied = match (
            object.get("max_tokens"),
            object.get("max_completion_tokens"),
        ) {
            (Some(value), None) | (None, Some(value)) => value.as_i64(),
            _ => None,
        };
        if supplied != Some(max_tokens) {
            return Err(Error::InvalidRequest(
                "max_tokens must match the request reservation".into(),
            ));
        }
        object.insert("model".into(), Value::String(self.model.clone()));
        if !self.ledger.reserve(scope.attempt_id, max_tokens).await? {
            return Err(Error::Conflict("model token budget exhausted".into()));
        }
        let sent = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&request)
            .send()
            .await;
        let response = match sent {
            Ok(response) if response.status().is_success() => response,
            Ok(response) => {
                let status = response.status();
                let _ = self.ledger.release(scope.attempt_id, max_tokens).await;
                tracing::warn!(%status, provider = %self.provider, "model gateway upstream rejected request");
                return Err(Error::Chat("model request failed".into()));
            }
            Err(_) => {
                let _ = self.ledger.release(scope.attempt_id, max_tokens).await;
                tracing::warn!(provider = %self.provider, "model gateway upstream unavailable");
                return Err(Error::Chat("model request failed".into()));
            }
        };
        let value: Value = match response.json().await {
            Ok(value) => value,
            Err(_) => {
                let _ = self.ledger.release(scope.attempt_id, max_tokens).await;
                return Err(Error::Chat("model response was invalid".into()));
            }
        };
        let usage = value.get("usage");
        let request_id = value.get("id").and_then(Value::as_str);
        let counts = usage.and_then(|usage| {
            Some((
                usage.get("prompt_tokens")?.as_i64()?,
                usage.get("completion_tokens")?.as_i64()?,
            ))
        });
        let Some((input_tokens, output_tokens)) = counts else {
            let _ = self.ledger.release(scope.attempt_id, max_tokens).await;
            return Err(Error::Chat("model response omitted usage".into()));
        };
        let Some(request_id) = request_id else {
            let _ = self.ledger.release(scope.attempt_id, max_tokens).await;
            return Err(Error::Chat("model response omitted request id".into()));
        };
        if input_tokens < 0 || output_tokens < 0 {
            let _ = self.ledger.release(scope.attempt_id, max_tokens).await;
            return Err(Error::Chat("model response usage was invalid".into()));
        }
        let recorded_at = Utc::now();
        let usage = ModelUsage {
            request_id: request_id.to_owned(),
            org_id: scope.org_id,
            project_id: scope.project_id,
            attempt_id: scope.attempt_id,
            provider: self.provider.clone(),
            model: self.model.clone(),
            input_tokens,
            output_tokens,
            month: workbench_core::domain::model_usage_month(recorded_at),
            recorded_at,
        };
        if let Err(error) = self.ledger.record(usage).await {
            let _ = self.ledger.release(scope.attempt_id, max_tokens).await;
            return Err(error);
        }
        self.ledger.release(scope.attempt_id, max_tokens).await?;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::State, http::HeaderMap, routing::post, Json, Router};
    use std::sync::Mutex;
    use workbench_core::{AttemptScope, ModelUsage};

    #[derive(Default)]
    struct FakeLedger {
        available: bool,
        calls: Mutex<Vec<&'static str>>,
        usage: Mutex<Vec<ModelUsage>>,
    }

    #[async_trait]
    impl GatewayLedger for FakeLedger {
        async fn reserve(&self, _: uuid::Uuid, _: i64) -> Result<bool> {
            self.calls.lock().unwrap().push("reserve");
            Ok(self.available)
        }
        async fn release(&self, _: uuid::Uuid, _: i64) -> Result<bool> {
            self.calls.lock().unwrap().push("release");
            Ok(true)
        }
        async fn record(&self, usage: ModelUsage) -> Result<bool> {
            self.calls.lock().unwrap().push("record");
            self.usage.lock().unwrap().push(usage);
            Ok(true)
        }
    }

    #[derive(Clone)]
    struct Upstream {
        response: Value,
        status: axum::http::StatusCode,
        seen: Arc<Mutex<Option<(String, Value)>>>,
    }

    async fn upstream(
        State(state): State<Upstream>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> (axum::http::StatusCode, Json<Value>) {
        *state.seen.lock().unwrap() = Some((
            headers
                .get("authorization")
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned(),
            body,
        ));
        (state.status, Json(state.response))
    }

    async fn gateway(
        response: Value,
        status: axum::http::StatusCode,
        available: bool,
    ) -> (
        OpenAiCompatibleGateway,
        Arc<FakeLedger>,
        Arc<Mutex<Option<(String, Value)>>>,
    ) {
        let seen = Arc::new(Mutex::new(None));
        let app = Router::new()
            .route("/v1/chat/completions", post(upstream))
            .with_state(Upstream {
                response,
                status,
                seen: seen.clone(),
            });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let ledger = Arc::new(FakeLedger {
            available,
            ..FakeLedger::default()
        });
        let adapter = OpenAiCompatibleGateway::with_ledger(
            format!("http://{address}/v1"),
            "openai-compatible",
            "fixed-model",
            "top-secret-provider-key",
            std::time::Duration::from_secs(3),
            ledger.clone(),
        )
        .unwrap();
        (adapter, ledger, seen)
    }

    fn request() -> Value {
        serde_json::json!({"model":"caller-model", "max_tokens":40, "messages":[{"role":"user", "content":"private prompt"}]})
    }

    fn scope() -> AttemptScope {
        AttemptScope {
            attempt_id: uuid::Uuid::new_v4(),
            project_id: uuid::Uuid::new_v4(),
            org_id: uuid::Uuid::new_v4(),
        }
    }

    #[tokio::test]
    async fn success_forwards_configured_upstream_and_records_usage() {
        let response = serde_json::json!({"id":"resp-1", "usage":{"prompt_tokens":8,"completion_tokens":10}, "choices":[]});
        let (gateway, ledger, seen) =
            gateway(response.clone(), axum::http::StatusCode::OK, true).await;
        assert_eq!(
            gateway.complete(scope(), 40, request()).await.unwrap(),
            response
        );
        let (auth, body) = seen.lock().unwrap().clone().unwrap();
        assert_eq!(auth, "Bearer top-secret-provider-key");
        assert_eq!(body["model"], "fixed-model");
        assert_eq!(body["messages"][0]["content"], "private prompt");
        assert_eq!(
            *ledger.calls.lock().unwrap(),
            ["reserve", "record", "release"]
        );
        assert_eq!(ledger.usage.lock().unwrap()[0].input_tokens, 8);
    }

    #[tokio::test]
    async fn upstream_error_is_sanitized_and_releases_budget() {
        let (gateway, ledger, _) = gateway(
            serde_json::json!({"error":"top-secret-provider-key private prompt"}),
            axum::http::StatusCode::BAD_REQUEST,
            true,
        )
        .await;
        let error = gateway.complete(scope(), 40, request()).await.unwrap_err();
        assert_eq!(error.to_string(), "chat failed: model request failed");
        assert_eq!(*ledger.calls.lock().unwrap(), ["reserve", "release"]);
        assert!(ledger.usage.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn missing_usage_fails_without_recording_and_releases_budget() {
        let (gateway, ledger, _) = gateway(
            serde_json::json!({"id":"resp-2", "choices":[]}),
            axum::http::StatusCode::OK,
            true,
        )
        .await;
        assert_eq!(
            gateway
                .complete(scope(), 40, request())
                .await
                .unwrap_err()
                .to_string(),
            "chat failed: model response omitted usage"
        );
        assert_eq!(*ledger.calls.lock().unwrap(), ["reserve", "release"]);
        assert!(ledger.usage.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn exhausted_budget_rejects_before_upstream() {
        let (gateway, ledger, seen) =
            gateway(serde_json::json!({}), axum::http::StatusCode::OK, false).await;
        assert_eq!(
            gateway
                .complete(scope(), 40, request())
                .await
                .unwrap_err()
                .to_string(),
            "conflict: model token budget exhausted"
        );
        assert_eq!(*ledger.calls.lock().unwrap(), ["reserve"]);
        assert!(seen.lock().unwrap().is_none());
    }
}
