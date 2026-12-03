//! Browser telemetry relay: forwards the console's OTLP/HTTP exports to the
//! configured collector so export credentials never reach the browser.

use crate::telemetry::{Signal, Target, TelemetryConfig};
use crate::web::AppState;
use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use std::time::Duration;

pub const MAX_RELAY_BODY: usize = 1024 * 1024;
const RELAY_TIMEOUT: Duration = Duration::from_secs(10);
const ACCEPTED_TYPES: [&str; 2] = ["application/json", "application/x-protobuf"];

/// Collector targets for the signals the browser may export.
#[derive(Clone, Default)]
pub struct Relay {
    /// Built only when a browser signal is active.
    client: Option<reqwest::Client>,
    traces: Option<Target>,
    logs: Option<Target>,
}

impl Relay {
    pub fn new(config: &TelemetryConfig) -> Self {
        let traces = config.target(Signal::Traces).cloned();
        let logs = config.target(Signal::Logs).cloned();
        let client = (traces.is_some() || logs.is_some()).then(|| {
            workbench_adapters::install_crypto_provider();
            reqwest::Client::builder()
                .timeout(RELAY_TIMEOUT)
                .build()
                .unwrap_or_default()
        });
        Self {
            client,
            traces,
            logs,
        }
    }

    async fn forward(&self, target: Option<&Target>, request: Request) -> Response {
        let (Some(client), Some(target)) = (&self.client, target) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let headers = request.headers();
        let Some(content_type) = headers
            .get(header::CONTENT_TYPE)
            .filter(|value| accepted(value))
            .cloned()
        else {
            return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
        };
        let encoding = headers.get(header::CONTENT_ENCODING).cloned();
        let Ok(body) = to_bytes(request.into_body(), MAX_RELAY_BODY).await else {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };

        let mut upstream = client
            .post(&target.endpoint)
            .header(header::CONTENT_TYPE, content_type)
            .body(body);
        if let Some(encoding) = encoding {
            upstream = upstream.header(header::CONTENT_ENCODING, encoding);
        }
        for (name, value) in &target.headers {
            upstream = upstream.header(name, value);
        }
        let upstream = match upstream.send().await {
            Ok(response) => response,
            Err(error) => {
                tracing::warn!(error = %error.without_url(), "telemetry relay could not reach the collector");
                return StatusCode::BAD_GATEWAY.into_response();
            }
        };

        let status = upstream.status();
        let content_type = upstream.headers().get(header::CONTENT_TYPE).cloned();
        let Ok(body) = upstream.bytes().await else {
            return StatusCode::BAD_GATEWAY.into_response();
        };
        let mut response = Response::builder().status(status.as_u16());
        if let Some(content_type) = content_type {
            response = response.header(header::CONTENT_TYPE, content_type);
        }
        response
            .body(Body::from(body))
            .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
    }
}

fn accepted(value: &HeaderValue) -> bool {
    value
        .to_str()
        .ok()
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| {
            ACCEPTED_TYPES
                .iter()
                .any(|accepted| media.trim().eq_ignore_ascii_case(accepted))
        })
}

pub async fn traces(State(state): State<AppState>, request: Request) -> Response {
    state
        .relay
        .forward(state.relay.traces.as_ref(), request)
        .await
}

pub async fn logs(State(state): State<AppState>, request: Request) -> Response {
    state
        .relay
        .forward(state.relay.logs.as_ref(), request)
        .await
}
