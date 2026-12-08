//! HTTP server instrumentation: span naming, context continuation, status,
//! and the request-duration histogram.

use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use opentelemetry::metrics::MeterProvider as _;
use opentelemetry::trace::{SpanKind, Status, TraceId, TracerProvider as _};
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider, SpanData};
use tower::ServiceExt;
use tracing_subscriber::layer::SubscriberExt;
use workbench_server::telemetry::{instrument_request, HttpMetrics};

struct Harness {
    router: Router,
    spans: InMemorySpanExporter,
    tracer: SdkTracerProvider,
    metrics: InMemoryMetricExporter,
    meter: SdkMeterProvider,
    _subscriber: tracing::subscriber::DefaultGuard,
}

async fn deny(request: Request, next: Next) -> Response {
    if request.uri().path() == "/private" {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(request).await
}

fn harness() -> Harness {
    opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());
    let spans = InMemorySpanExporter::default();
    let tracer = SdkTracerProvider::builder()
        .with_simple_exporter(spans.clone())
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(tracer.tracer("test")));
    let metrics = InMemoryMetricExporter::default();
    let meter = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(metrics.clone()).build())
        .build();

    let router = Router::new()
        .route("/items/{id}", get(|| async { "ok" }))
        .route("/api/invites/{token}/accept", post(|| async { "ok" }))
        .route("/private", get(|| async { "secret" }))
        .route("/boom", get(|| async { StatusCode::INTERNAL_SERVER_ERROR }))
        .route("/otlp/v1/traces", post(|| async { StatusCode::ACCEPTED }))
        .layer(axum::middleware::from_fn(deny))
        .layer(axum::middleware::from_fn_with_state(
            HttpMetrics::new(&meter.meter("test")),
            instrument_request,
        ));
    Harness {
        router,
        spans,
        tracer,
        metrics,
        meter,
        _subscriber: tracing::subscriber::set_default(subscriber),
    }
}

impl Harness {
    async fn send(&self, request: Request<Body>) -> StatusCode {
        self.router.clone().oneshot(request).await.unwrap().status()
    }

    fn finished(&self) -> Vec<SpanData> {
        self.tracer.force_flush().unwrap();
        self.spans.get_finished_spans().unwrap()
    }
}

fn get_request(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn span_is_named_after_the_route_template() {
    let harness = harness();
    assert_eq!(
        harness.send(get_request("/items/42?secret=1")).await,
        StatusCode::OK
    );

    let spans = harness.finished();
    assert_eq!(spans.len(), 1);
    let span = &spans[0];
    assert_eq!(span.name, "GET /items/{id}");
    assert_eq!(span.span_kind, SpanKind::Server);
    let attribute = |key: &str| {
        span.attributes
            .iter()
            .find(|kv| kv.key.as_str() == key)
            .map(|kv| kv.value.to_string())
    };
    assert_eq!(attribute("http.route").as_deref(), Some("/items/{id}"));
    assert_eq!(attribute("url.path").as_deref(), Some("/items/{id}"));
    assert_eq!(
        attribute("http.response.status_code").as_deref(),
        Some("200")
    );
    assert!(span
        .attributes
        .iter()
        .all(|kv| !kv.value.to_string().contains("secret")));
}

#[tokio::test(flavor = "current_thread")]
async fn incoming_traceparent_is_continued() {
    let harness = harness();
    let request = Request::builder()
        .uri("/items/1")
        .header(
            "traceparent",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        )
        .body(Body::empty())
        .unwrap();
    harness.send(request).await;

    let span = &harness.finished()[0];
    assert_eq!(
        span.span_context.trace_id(),
        TraceId::from_hex("4bf92f3577b34da6a3ce929d0e0e4736").unwrap()
    );
    assert_eq!(span.parent_span_id.to_string(), "00f067aa0ba902b7");
}

#[tokio::test(flavor = "current_thread")]
async fn rejected_requests_are_traced() {
    let harness = harness();
    assert_eq!(
        harness.send(get_request("/private")).await,
        StatusCode::UNAUTHORIZED
    );
    let span = &harness.finished()[0];
    assert_eq!(span.name, "GET /private");
    assert_eq!(span.status, Status::Unset);
}

#[tokio::test(flavor = "current_thread")]
async fn server_errors_mark_the_span_as_error() {
    let harness = harness();
    harness.send(get_request("/boom")).await;
    let span = &harness.finished()[0];
    assert!(matches!(span.status, Status::Error { .. }));
}

#[tokio::test(flavor = "current_thread")]
async fn unmatched_requests_use_the_method_alone() {
    let harness = harness();
    harness.send(get_request("/nowhere")).await;
    assert_eq!(harness.finished()[0].name, "GET");
}

#[tokio::test(flavor = "current_thread")]
async fn relay_requests_are_not_traced() {
    let harness = harness();
    let request = Request::builder()
        .method("POST")
        .uri("/otlp/v1/traces")
        .body(Body::empty())
        .unwrap();
    harness.send(request).await;
    assert!(harness.finished().is_empty());
}

#[tokio::test(flavor = "current_thread")]
async fn request_duration_is_recorded_per_route_and_status() {
    let harness = harness();
    harness.send(get_request("/items/7")).await;
    harness.meter.force_flush().unwrap();

    let exported = harness.metrics.get_finished_metrics().unwrap();
    let metric = exported
        .iter()
        .flat_map(|resource| resource.scope_metrics())
        .flat_map(|scope| scope.metrics())
        .find(|metric| metric.name() == "http.server.request.duration")
        .expect("duration histogram exported");
    assert_eq!(metric.unit(), "s");
    let AggregatedMetrics::F64(MetricData::Histogram(histogram)) = metric.data() else {
        panic!("expected an f64 histogram");
    };
    let point = histogram.data_points().next().expect("one data point");
    assert_eq!(point.count(), 1);
    let attributes: Vec<String> = point
        .attributes()
        .map(|kv| format!("{}={}", kv.key, kv.value))
        .collect();
    assert!(attributes.contains(&"http.route=/items/{id}".to_string()));
    assert!(attributes.contains(&"http.request.method=GET".to_string()));
    assert!(attributes.contains(&"http.response.status_code=200".to_string()));
}

#[tokio::test(flavor = "current_thread")]
async fn invite_token_is_not_recorded_in_http_spans() {
    let harness = harness();
    let token = "raw-invite-secret";
    assert_eq!(
        harness
            .send(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/invites/{token}/accept"))
                    .body(Body::empty())
                    .unwrap()
            )
            .await,
        StatusCode::OK
    );

    let spans = harness.finished();
    assert_eq!(spans.len(), 1);
    let span = &spans[0];
    assert_eq!(span.name, "POST /api/invites/{token}/accept");
    assert!(span
        .attributes
        .iter()
        .all(|attribute| { !attribute.value.to_string().contains(token) }));
}
