use async_trait::async_trait;
use chrono::Utc;
use serde_json::Value;
use std::sync::Arc;
use tracing::Instrument;
use tracing_opentelemetry::OpenTelemetrySpanExt;
use workbench_core::{
    domain::ModelUsage, AttemptScope, Error, ModelGateway, Result, Store, VerifiedScope,
};

const MAX_GATEWAY_REQUEST_BYTES: usize = 1_048_576;
const MAX_GATEWAY_RESPONSE_BYTES: usize = 1_048_576;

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
            .redirect(reqwest::redirect::Policy::none())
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
        scope: VerifiedScope,
        max_tokens: i64,
        request: Value,
    ) -> Result<Value> {
        self.complete_scoped(scope.scope(), max_tokens, request)
            .await
    }
}

impl OpenAiCompatibleGateway {
    async fn complete_scoped(
        &self,
        scope: AttemptScope,
        max_tokens: i64,
        request: Value,
    ) -> Result<Value> {
        let span = tracing::info_span!(
            "model_gateway.request",
            workbench.attempt.id = %scope.attempt_id,
            workbench.project.id = %scope.project_id,
            workbench.org.id = %scope.org_id,
            workbench.model.provider = %self.provider,
            workbench.model.name = %self.model,
            workbench.upstream.status_code = tracing::field::Empty,
            workbench.usage.input_tokens = tracing::field::Empty,
            workbench.usage.output_tokens = tracing::field::Empty,
            workbench.outcome = tracing::field::Empty,
        );
        let result = self
            .complete_scoped_inner(scope, max_tokens, request)
            .instrument(span.clone())
            .await;
        span.record(
            "workbench.outcome",
            if result.is_ok() { "success" } else { "failed" },
        );
        if result.is_err() {
            span.record("otel.status_code", "error");
            span.set_status(opentelemetry::trace::Status::error(""));
        }
        if let Ok(response) = &result {
            if let Some(tokens) = response
                .pointer("/usage/prompt_tokens")
                .and_then(Value::as_i64)
            {
                span.record("workbench.usage.input_tokens", tokens);
            }
            if let Some(tokens) = response
                .pointer("/usage/completion_tokens")
                .and_then(Value::as_i64)
            {
                span.record("workbench.usage.output_tokens", tokens);
            }
        }
        result
    }

    async fn complete_scoped_inner(
        &self,
        scope: AttemptScope,
        max_tokens: i64,
        request: Value,
    ) -> Result<Value> {
        if max_tokens <= 0 {
            return Err(Error::InvalidRequest("max_tokens must be positive".into()));
        }
        let object = request
            .as_object()
            .ok_or_else(|| Error::InvalidRequest("request must be an object".into()))?;
        let incoming_bytes = serde_json::to_vec(&request)
            .map_err(|_| Error::InvalidRequest("request must be valid JSON".into()))?;
        if incoming_bytes.len() > MAX_GATEWAY_REQUEST_BYTES {
            return Err(Error::InvalidRequest("model request is too large".into()));
        }
        if object.get("stream").and_then(Value::as_bool) == Some(true) {
            return Err(Error::InvalidRequest(
                "streaming model responses are not supported".into(),
            ));
        }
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
        let mut upstream_body = serde_json::Map::new();
        for key in [
            "messages",
            "tools",
            "tool_choice",
            "parallel_tool_calls",
            "temperature",
            "top_p",
            "max_tokens",
            "max_completion_tokens",
            "stop",
            "presence_penalty",
            "frequency_penalty",
            "logit_bias",
            "logprobs",
            "top_logprobs",
            "response_format",
            "seed",
            "user",
            "reasoning_effort",
            "verbosity",
        ] {
            if let Some(value) = object.get(key) {
                upstream_body.insert(key.to_owned(), value.clone());
            }
        }
        upstream_body.insert("model".into(), Value::String(self.model.clone()));
        upstream_body.insert("n".into(), Value::from(1));
        let request = Value::Object(upstream_body);
        let request_bytes = serde_json::to_vec(&request)
            .map_err(|_| Error::InvalidRequest("request must be valid JSON".into()))?;
        if request_bytes.len() > MAX_GATEWAY_REQUEST_BYTES {
            return Err(Error::InvalidRequest("model request is too large".into()));
        }
        let prompt_estimate = incoming_bytes.len().div_ceil(3) as i64;
        let reservation = max_tokens
            .checked_add(prompt_estimate)
            .ok_or_else(|| Error::InvalidRequest("model token reservation is too large".into()))?;
        if !self.ledger.reserve(scope.attempt_id, reservation).await? {
            return Err(Error::BudgetExhausted);
        }
        let request_id = uuid::Uuid::new_v4().to_string();
        let this = self.clone_for_task();
        let task_request_id = request_id.clone();
        let task = tokio::spawn(
            async move {
                this.dispatch_and_account(scope, reservation, request, task_request_id)
                    .await
            }
            .instrument(tracing::Span::current()),
        );
        match task.await {
            Ok(result) => result,
            Err(error) => {
                tracing::error!(
                    error = %error,
                    is_cancelled = error.is_cancelled(),
                    is_panic = error.is_panic(),
                    provider = %self.provider,
                    "model gateway task failed"
                );
                self.record_estimated_and_release(scope, reservation, &request_id)
                    .await?;
                Err(Error::Chat("model request failed".into()))
            }
        }
    }

    fn clone_for_task(&self) -> Self {
        Self {
            client: self.client.clone(),
            base_url: self.base_url.clone(),
            provider: self.provider.clone(),
            model: self.model.clone(),
            api_key: self.api_key.clone(),
            ledger: self.ledger.clone(),
        }
    }

    async fn dispatch_and_account(
        &self,
        scope: AttemptScope,
        reservation: i64,
        request: Value,
        request_id: String,
    ) -> Result<Value> {
        let response = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&request)
            .send()
            .await;
        let response = match response {
            Ok(response) => response,
            Err(error) if error.is_connect() => {
                self.release_reservation(scope.attempt_id, reservation, "before upstream dispatch")
                    .await;
                tracing::warn!(provider = %self.provider, is_timeout = error.is_timeout(), is_connect = error.is_connect(), "model gateway upstream transport failed before dispatch");
                return Err(Error::Chat("model request failed".into()));
            }
            Err(error) => {
                tracing::warn!(provider = %self.provider, is_timeout = error.is_timeout(), is_connect = error.is_connect(), "model gateway upstream request failed");
                self.record_estimated_and_release(scope, reservation, &request_id)
                    .await?;
                return Err(Error::Chat("model request failed".into()));
            }
        };
        tracing::Span::current().record(
            "workbench.upstream.status_code",
            i64::from(response.status().as_u16()),
        );
        if !response.status().is_success() {
            tracing::warn!(status = %response.status(), provider = %self.provider, "model gateway upstream rejected request");
            self.record_estimated_and_release(scope, reservation, &request_id)
                .await?;
            return Err(Error::Chat("model request failed".into()));
        }
        let value = match read_bounded_json(response, MAX_GATEWAY_RESPONSE_BYTES).await {
            Ok(value) => value,
            Err(error) => {
                self.record_estimated_and_release(scope, reservation, &request_id)
                    .await?;
                return Err(error);
            }
        };
        let Some(input_tokens) = value
            .pointer("/usage/prompt_tokens")
            .and_then(Value::as_i64)
        else {
            self.record_estimated_and_release(scope, reservation, &request_id)
                .await?;
            return Err(Error::Chat("model response omitted usage".into()));
        };
        let Some(output_tokens) = value
            .pointer("/usage/completion_tokens")
            .and_then(Value::as_i64)
        else {
            self.record_estimated_and_release(scope, reservation, &request_id)
                .await?;
            return Err(Error::Chat("model response omitted usage".into()));
        };
        if input_tokens < 0 || output_tokens < 0 {
            self.record_estimated_and_release(scope, reservation, &request_id)
                .await?;
            return Err(Error::Chat("model response usage was invalid".into()));
        }
        let Some(_provider_request_id) = value.get("id").and_then(Value::as_str) else {
            self.record_estimated_and_release(scope, reservation, &request_id)
                .await?;
            return Err(Error::Chat("model response omitted request id".into()));
        };
        tracing::Span::current().record("workbench.usage.input_tokens", input_tokens);
        tracing::Span::current().record("workbench.usage.output_tokens", output_tokens);
        let recorded_at = Utc::now();
        let usage = ModelUsage {
            request_id: request_id.clone(),
            estimated: false,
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
        match self.ledger.record(usage).await {
            Ok(true) => {}
            Ok(false) => {
                self.release_reservation(
                    scope.attempt_id,
                    reservation,
                    "after duplicate usage recording",
                )
                .await;
                return Ok(value);
            }
            Err(Error::Conflict(message)) if message.contains("request id was reused") => {
                self.release_reservation(
                    scope.attempt_id,
                    reservation,
                    "after duplicate usage recording",
                )
                .await;
                return Ok(value);
            }
            Err(_) => {
                tracing::error!(provider = %self.provider, "model usage could not be recorded");
                self.record_estimated_and_release(scope, reservation, &request_id)
                    .await?;
                return Err(Error::Chat("model usage could not be recorded".into()));
            }
        }
        self.release_reservation(scope.attempt_id, reservation, "after usage recording")
            .await;
        Ok(value)
    }

    async fn record_estimated_and_release(
        &self,
        scope: AttemptScope,
        reservation: i64,
        request_id: &str,
    ) -> Result<()> {
        let recorded_at = Utc::now();
        match self
            .ledger
            .record(ModelUsage {
                request_id: request_id.to_owned(),
                estimated: true,
                org_id: scope.org_id,
                project_id: scope.project_id,
                attempt_id: scope.attempt_id,
                provider: self.provider.clone(),
                model: self.model.clone(),
                input_tokens: reservation,
                output_tokens: 0,
                month: workbench_core::domain::model_usage_month(recorded_at),
                recorded_at,
            })
            .await
        {
            Ok(_) => {}
            Err(Error::Conflict(message)) if message.contains("request id was reused") => {}
            Err(error) => return Err(error),
        }
        self.release_reservation(
            scope.attempt_id,
            reservation,
            "after estimated usage recording",
        )
        .await;
        Ok(())
    }

    async fn release_reservation(&self, attempt_id: uuid::Uuid, tokens: i64, phase: &str) {
        match self.ledger.release(attempt_id, tokens).await {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(provider = %self.provider, phase, "model gateway reservation was already released")
            }
            Err(error) => {
                tracing::error!(error = %error, provider = %self.provider, phase, "model gateway failed to release reservation")
            }
        }
    }
}

async fn read_bounded_json(response: reqwest::Response, limit: usize) -> Result<Value> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(Error::Chat("model response was too large".into()));
    }
    let mut response = response;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| Error::Chat("model response was invalid".into()))?
    {
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(Error::Chat("model response was too large".into()));
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| Error::Chat("model response was invalid".into()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use axum::{
        extract::State,
        http::{HeaderMap, StatusCode},
        response::IntoResponse,
        routing::post,
        Json, Router,
    };
    use opentelemetry::trace::TracerProvider as _;
    use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;
    use tracing_subscriber::layer::SubscriberExt;
    use workbench_core::{AttemptScope, ModelUsage};

    pub(crate) struct SpanTelemetry {
        pub(crate) exporter: InMemorySpanExporter,
        pub(crate) provider: SdkTracerProvider,
        _subscriber: tracing::subscriber::DefaultGuard,
    }

    pub(crate) fn span_telemetry() -> SpanTelemetry {
        static GLOBAL: std::sync::Once = std::sync::Once::new();
        GLOBAL.call_once(|| {
            let _ = tracing::subscriber::set_global_default(tracing_subscriber::registry());
        });
        let exporter = InMemorySpanExporter::default();
        let provider = SdkTracerProvider::builder()
            .with_simple_exporter(exporter.clone())
            .build();
        let subscriber = tracing_subscriber::registry()
            .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
        SpanTelemetry {
            exporter,
            provider,
            _subscriber: tracing::subscriber::set_default(subscriber),
        }
    }

    pub(crate) fn assert_safe_attributes(span: &opentelemetry_sdk::trace::SpanData) {
        const ALLOWED: &[&str] = &[
            "code.file.path",
            "code.line.number",
            "code.module.name",
            "thread.id",
            "thread.name",
            "target",
            "busy_ns",
            "idle_ns",
            "workbench.attempt.id",
            "workbench.project.id",
            "workbench.org.id",
            "workbench.model.provider",
            "workbench.model.name",
            "workbench.exit_code",
            "workbench.upstream.status_code",
            "workbench.usage.input_tokens",
            "workbench.usage.output_tokens",
            "workbench.outcome",
            "otel.status_code",
        ];
        let values = span
            .attributes
            .iter()
            .map(|attribute| {
                let key = attribute.key.as_str();
                assert!(
                    ALLOWED.contains(&key),
                    "unexpected telemetry attribute: {key}"
                );
                attribute.value.to_string()
            })
            .chain(std::iter::once(span.name.to_string()))
            .collect::<Vec<_>>();
        for value in values {
            for sensitive in [
                "private prompt marker",
                "gateway token marker",
                "generated source marker",
                "top-secret-provider-key",
                "response body marker",
                "upstream body marker",
            ] {
                assert!(
                    !value.contains(sensitive),
                    "sensitive telemetry value: {value}"
                );
            }
        }
    }

    pub(crate) fn assert_safe_events(span: &opentelemetry_sdk::trace::SpanData) {
        const ALLOWED: &[&str] = &[
            "code.file.path",
            "code.line.number",
            "code.module.name",
            "thread.id",
            "thread.name",
            "target",
            "level",
            "busy_ns",
            "idle_ns",
            "message",
            "provider",
            "status",
            "is_timeout",
            "is_connect",
        ];
        for event in span.events.iter() {
            assert!(!event.name.is_empty(), "span event has no name");
            let values = event
                .attributes
                .iter()
                .map(|attribute| {
                    let key = attribute.key.as_str();
                    assert!(ALLOWED.contains(&key), "unexpected event attribute: {key}");
                    attribute.value.to_string()
                })
                .chain(std::iter::once(event.name.to_string()));
            for value in values {
                for sensitive in [
                    "private prompt marker",
                    "gateway token marker",
                    "generated source marker",
                    "top-secret-provider-key",
                    "response body marker",
                    "upstream body marker",
                ] {
                    assert!(
                        !value.contains(sensitive),
                        "sensitive telemetry event value: {value}"
                    );
                }
            }
        }
    }

    #[derive(Default)]
    struct FakeLedger {
        available: bool,
        calls: Mutex<Vec<&'static str>>,
        usage: Mutex<Vec<ModelUsage>>,
        record_false: AtomicBool,
        fail_after_record: AtomicBool,
        panic_on_release_once: AtomicBool,
    }

    #[async_trait]
    impl GatewayLedger for FakeLedger {
        async fn reserve(&self, _: uuid::Uuid, _: i64) -> Result<bool> {
            self.calls.lock().unwrap().push("reserve");
            Ok(self.available)
        }
        async fn release(&self, _: uuid::Uuid, _: i64) -> Result<bool> {
            self.calls.lock().unwrap().push("release");
            assert!(
                !self.panic_on_release_once.swap(false, Ordering::SeqCst),
                "injected release panic"
            );
            Ok(true)
        }
        async fn record(&self, usage: ModelUsage) -> Result<bool> {
            self.calls.lock().unwrap().push("record");
            let mut rows = self.usage.lock().unwrap();
            if let Some(existing) = rows.iter().find(|row| row.request_id == usage.request_id) {
                if existing == &usage {
                    return Ok(false);
                }
                return Err(Error::Conflict(
                    "provider request id was reused with different usage".into(),
                ));
            }
            rows.push(usage);
            if self.fail_after_record.swap(false, Ordering::SeqCst) {
                return Err(Error::Store("record acknowledgement was lost".into()));
            }
            if self.record_false.swap(false, Ordering::SeqCst) {
                return Ok(false);
            }
            Ok(true)
        }
    }

    #[derive(Clone)]
    struct Upstream {
        response: String,
        status: StatusCode,
        seen: Arc<Mutex<Option<(String, Value)>>>,
        delay: std::time::Duration,
    }

    async fn upstream(
        State(state): State<Upstream>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> impl IntoResponse {
        *state.seen.lock().unwrap() = Some((
            headers
                .get("authorization")
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned(),
            body,
        ));
        tokio::time::sleep(state.delay).await;
        (
            state.status,
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            state.response,
        )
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
        gateway_with_body(
            response.to_string(),
            status,
            available,
            std::time::Duration::ZERO,
            std::time::Duration::from_secs(3),
        )
        .await
    }

    async fn gateway_with_body(
        response: String,
        status: StatusCode,
        available: bool,
        delay: std::time::Duration,
        timeout: std::time::Duration,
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
                delay,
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
            timeout,
            ledger.clone(),
        )
        .unwrap();
        (adapter, ledger, seen)
    }

    fn request() -> Value {
        serde_json::json!({"model":"caller-model", "max_tokens":40, "messages":[{"role":"user", "content":"private prompt"}], "stream_options":{"include_usage":true}, "unknown_field":"drop me"})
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
            gateway
                .complete_scoped(scope(), 40, request())
                .await
                .unwrap(),
            response
        );
        let (auth, body) = seen.lock().unwrap().clone().unwrap();
        assert_eq!(auth, "Bearer top-secret-provider-key");
        assert_eq!(body["model"], "fixed-model");
        assert_eq!(body["messages"][0]["content"], "private prompt");
        assert_eq!(body["n"], 1);
        assert!(body.get("stream_options").is_none());
        assert!(body.get("unknown_field").is_none());
        assert_eq!(
            *ledger.calls.lock().unwrap(),
            ["reserve", "record", "release"]
        );
        assert_eq!(ledger.usage.lock().unwrap()[0].input_tokens, 8);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn gateway_telemetry_records_usage_without_request_content_or_credentials() {
        let telemetry = span_telemetry();
        let response = serde_json::json!({
            "id":"resp-1",
            "usage":{"prompt_tokens":8,"completion_tokens":10},
            "choices":[{"message":{"content":"generated source marker"}}]
        });
        let (gateway, _, _) = gateway(response, StatusCode::OK, true).await;
        let request = serde_json::json!({
            "model":"caller-model",
            "max_tokens":40,
            "messages":[{"role":"user", "content":"private prompt marker"}]
        });
        gateway.complete_scoped(scope(), 40, request).await.unwrap();

        telemetry.provider.force_flush().unwrap();
        let spans = telemetry.exporter.get_finished_spans().unwrap();
        let span = spans
            .iter()
            .find(|span| span.name == "model_gateway.request")
            .expect("gateway request span");
        assert_safe_attributes(span);
        assert_safe_events(span);
        assert!(span.attributes.iter().any(|kv| {
            kv.key.as_str() == "workbench.usage.input_tokens" && kv.value.to_string() == "8"
        }));
        assert!(span.attributes.iter().any(|kv| {
            kv.key.as_str() == "workbench.usage.output_tokens" && kv.value.to_string() == "10"
        }));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn upstream_4xx_body_is_absent_from_spans_and_events() {
        let telemetry = span_telemetry();
        let body_marker = "upstream body marker";
        let (gateway, _, _) = gateway(
            serde_json::json!({"error": body_marker}),
            StatusCode::BAD_REQUEST,
            true,
        )
        .await;
        let error = gateway
            .complete_scoped(
                scope(),
                40,
                serde_json::json!({
                    "model":"caller-model",
                    "max_tokens":40,
                    "messages":[{"role":"user", "content":"private prompt marker"}]
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "chat failed: model request failed");

        telemetry.provider.force_flush().unwrap();
        let spans = telemetry.exporter.get_finished_spans().unwrap();
        let span = spans
            .iter()
            .find(|span| span.name == "model_gateway.request")
            .expect("gateway request span");
        assert_safe_attributes(span);
        assert_safe_events(span);
        assert!(format!("{:?}", span.status).contains("Error"));
        assert!(span.events.iter().any(|event| {
            event
                .name
                .contains("model gateway upstream rejected request")
        }));
        assert!(span.events.iter().all(|event| {
            !event.name.contains(body_marker)
                && event
                    .attributes
                    .iter()
                    .all(|attribute| !attribute.value.to_string().contains(body_marker))
        }));
    }

    #[tokio::test]
    async fn upstream_error_records_conservative_usage_and_releases_budget() {
        let (gateway, ledger, _) = gateway(
            serde_json::json!({"error":"top-secret-provider-key private prompt"}),
            axum::http::StatusCode::BAD_REQUEST,
            true,
        )
        .await;
        let error = gateway
            .complete_scoped(scope(), 40, request())
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "chat failed: model request failed");
        assert_eq!(
            *ledger.calls.lock().unwrap(),
            ["reserve", "record", "release"]
        );
        let usage = &ledger.usage.lock().unwrap()[0];
        assert_eq!(
            usage.input_tokens,
            40 + serde_json::to_vec(&request()).unwrap().len().div_ceil(3) as i64
        );
        assert_eq!(usage.output_tokens, 0);
        assert!(usage.estimated);
    }

    #[tokio::test]
    async fn missing_usage_records_conservative_usage_and_releases_budget() {
        let (gateway, ledger, _) = gateway(
            serde_json::json!({"id":"resp-2", "choices":[]}),
            axum::http::StatusCode::OK,
            true,
        )
        .await;
        assert_eq!(
            gateway
                .complete_scoped(scope(), 40, request())
                .await
                .unwrap_err()
                .to_string(),
            "chat failed: model response omitted usage"
        );
        assert_eq!(
            *ledger.calls.lock().unwrap(),
            ["reserve", "record", "release"]
        );
        assert_eq!(ledger.usage.lock().unwrap()[0].output_tokens, 0);
        assert!(ledger.usage.lock().unwrap()[0].estimated);
    }

    #[tokio::test]
    async fn false_estimate_recording_still_releases_reservation() {
        let (gateway, ledger, _) = gateway(
            serde_json::json!({"id":"missing-usage","choices":[]}),
            StatusCode::OK,
            true,
        )
        .await;
        ledger.record_false.store(true, Ordering::SeqCst);
        assert!(gateway
            .complete_scoped(scope(), 40, request())
            .await
            .is_err());
        assert_eq!(
            *ledger.calls.lock().unwrap(),
            ["reserve", "record", "release"]
        );
        assert_eq!(ledger.usage.lock().unwrap().len(), 1);
        assert!(ledger.usage.lock().unwrap()[0].estimated);
    }

    #[tokio::test]
    async fn panic_after_estimate_retries_same_id_and_releases_reservation() {
        let (gateway, ledger, _) = gateway(
            serde_json::json!({"error":"upstream failed"}),
            StatusCode::BAD_REQUEST,
            true,
        )
        .await;
        ledger.panic_on_release_once.store(true, Ordering::SeqCst);
        assert!(gateway
            .complete_scoped(scope(), 40, request())
            .await
            .is_err());
        assert_eq!(
            *ledger.calls.lock().unwrap(),
            ["reserve", "record", "release", "record", "release"]
        );
        assert_eq!(ledger.usage.lock().unwrap().len(), 1);
        assert!(ledger.usage.lock().unwrap()[0].estimated);
    }

    #[tokio::test]
    async fn lost_real_record_ack_does_not_duplicate_estimate_or_leak_reservation() {
        let (gateway, ledger, _) = gateway(
            serde_json::json!({"id":"response-1","usage":{"prompt_tokens":8,"completion_tokens":10},"choices":[]}),
            StatusCode::OK,
            true,
        )
        .await;
        ledger.fail_after_record.store(true, Ordering::SeqCst);
        assert!(gateway
            .complete_scoped(scope(), 40, request())
            .await
            .is_err());
        assert_eq!(
            *ledger.calls.lock().unwrap(),
            ["reserve", "record", "record", "release"]
        );
        assert_eq!(ledger.usage.lock().unwrap().len(), 1);
        assert!(!ledger.usage.lock().unwrap()[0].estimated);
    }

    #[tokio::test]
    async fn timeout_after_dispatch_records_conservative_usage() {
        let (gateway, ledger, seen) = gateway_with_body(
            serde_json::json!({"id":"late","usage":{"prompt_tokens":8,"completion_tokens":10}})
                .to_string(),
            StatusCode::OK,
            true,
            std::time::Duration::from_millis(100),
            std::time::Duration::from_millis(10),
        )
        .await;
        assert!(gateway
            .complete_scoped(scope(), 40, request())
            .await
            .is_err());
        assert!(seen.lock().unwrap().is_some());
        assert_eq!(
            *ledger.calls.lock().unwrap(),
            ["reserve", "record", "release"]
        );
        assert!(ledger.usage.lock().unwrap()[0].estimated);
    }

    #[tokio::test]
    async fn exhausted_budget_rejects_before_upstream() {
        let (gateway, ledger, seen) =
            gateway(serde_json::json!({}), axum::http::StatusCode::OK, false).await;
        assert_eq!(
            gateway
                .complete_scoped(scope(), 40, request())
                .await
                .unwrap_err()
                .to_string(),
            "model token budget exhausted"
        );
        assert_eq!(*ledger.calls.lock().unwrap(), ["reserve"]);
        assert!(seen.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn streaming_request_is_rejected_without_upstream_call() {
        let (gateway, ledger, seen) = gateway(serde_json::json!({}), StatusCode::OK, true).await;
        let mut request = request();
        request["stream"] = Value::Bool(true);
        assert!(gateway.complete_scoped(scope(), 40, request).await.is_err());
        assert!(seen.lock().unwrap().is_none());
        assert!(ledger.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn missing_provider_request_id_records_estimated_usage() {
        let (gateway, ledger, _) = gateway(
            serde_json::json!({"usage":{"prompt_tokens":8,"completion_tokens":10},"choices":[]}),
            StatusCode::OK,
            true,
        )
        .await;
        assert!(gateway
            .complete_scoped(scope(), 40, request())
            .await
            .is_err());
        assert_eq!(
            *ledger.calls.lock().unwrap(),
            ["reserve", "record", "release"]
        );
        assert!(ledger.usage.lock().unwrap()[0].estimated);
    }

    #[tokio::test]
    async fn invalid_json_after_dispatch_records_estimated_usage() {
        let (gateway, ledger, seen) = gateway_with_body(
            "{".into(),
            StatusCode::OK,
            true,
            std::time::Duration::ZERO,
            std::time::Duration::from_secs(3),
        )
        .await;
        assert!(gateway
            .complete_scoped(scope(), 40, request())
            .await
            .is_err());
        assert!(seen.lock().unwrap().is_some());
        assert_eq!(
            *ledger.calls.lock().unwrap(),
            ["reserve", "record", "release"]
        );
        assert!(ledger.usage.lock().unwrap()[0].estimated);
    }

    #[tokio::test]
    async fn refused_connection_releases_reservation() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let ledger = Arc::new(FakeLedger {
            available: true,
            ..FakeLedger::default()
        });
        let gateway = OpenAiCompatibleGateway::with_ledger(
            format!("http://{address}/v1"),
            "fake",
            "fixed-model",
            "key",
            std::time::Duration::from_secs(3),
            ledger.clone(),
        )
        .unwrap();
        assert!(gateway
            .complete_scoped(scope(), 40, request())
            .await
            .is_err());
        assert_eq!(*ledger.calls.lock().unwrap(), ["reserve", "release"]);
    }

    #[tokio::test]
    async fn dropping_handler_does_not_skip_usage_accounting() {
        let response = serde_json::json!({"id":"resp-1","usage":{"prompt_tokens":8,"completion_tokens":10},"choices":[]});
        let (gateway, ledger, seen) = gateway_with_body(
            response.to_string(),
            StatusCode::OK,
            true,
            std::time::Duration::from_millis(100),
            std::time::Duration::from_secs(3),
        )
        .await;
        let request_task =
            tokio::spawn(async move { gateway.complete_scoped(scope(), 40, request()).await });
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while seen.lock().unwrap().is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        request_task.abort();
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert_eq!(
            *ledger.calls.lock().unwrap(),
            ["reserve", "record", "release"]
        );
    }

    #[tokio::test]
    async fn oversized_request_is_rejected_before_reserving() {
        let (gateway, ledger, seen) = gateway(serde_json::json!({}), StatusCode::OK, true).await;
        let request = serde_json::json!({
            "max_tokens":40,
            "messages":[{"role":"user","content":"x"}],
            "unknown_field":"x".repeat(MAX_GATEWAY_REQUEST_BYTES),
        });
        assert!(gateway.complete_scoped(scope(), 40, request).await.is_err());
        assert!(ledger.calls.lock().unwrap().is_empty());
        assert!(seen.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn oversized_response_records_estimated_usage() {
        let response = format!(
            "{{\"id\":\"large\",\"padding\":\"{}\"}}",
            "x".repeat(MAX_GATEWAY_RESPONSE_BYTES)
        );
        let (gateway, ledger, seen) = gateway_with_body(
            response,
            StatusCode::OK,
            true,
            std::time::Duration::ZERO,
            std::time::Duration::from_secs(3),
        )
        .await;
        assert!(gateway
            .complete_scoped(scope(), 40, request())
            .await
            .is_err());
        assert!(seen.lock().unwrap().is_some());
        assert_eq!(
            *ledger.calls.lock().unwrap(),
            ["reserve", "record", "release"]
        );
        assert!(ledger.usage.lock().unwrap()[0].estimated);
    }
}
