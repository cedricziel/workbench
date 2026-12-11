//! OpenTelemetry wiring: `OTEL_*` configuration, OTLP/HTTP providers, the
//! `tracing` subscriber, and HTTP server instrumentation.

use anyhow::{bail, Context as _};
use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use opentelemetry::metrics::{Histogram, Meter};
use opentelemetry::propagation::Extractor;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry::{global, KeyValue};
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_otlp::{Protocol, WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::logs::SdkLoggerProvider;
use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::SdkTracerProvider;
use opentelemetry_sdk::Resource;
use std::collections::HashMap;
use std::time::Instant;
use tracing::Instrument;
use tracing_opentelemetry::OpenTelemetrySpanExt;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

const DEFAULT_SERVICE_NAME: &str = "workbench";
const SCOPE: &str = "workbench";
/// The exporter's own HTTP stack must never feed back into the exporter.
const EXPORTER_TARGETS: [&str; 5] = ["opentelemetry", "hyper", "h2", "reqwest", "tower"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Traces,
    Logs,
    Metrics,
}

impl Signal {
    fn name(self) -> &'static str {
        match self {
            Signal::Traces => "TRACES",
            Signal::Logs => "LOGS",
            Signal::Metrics => "METRICS",
        }
    }

    fn path(self) -> &'static str {
        match self {
            Signal::Traces => "v1/traces",
            Signal::Logs => "v1/logs",
            Signal::Metrics => "v1/metrics",
        }
    }
}

/// Where one signal is exported, as resolved from the environment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub endpoint: String,
    pub headers: Vec<(String, String)>,
}

/// Telemetry settings read from the standard `OTEL_*` variables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TelemetryConfig {
    pub traces: Option<Target>,
    pub logs: Option<Target>,
    pub metrics: Option<Target>,
    pub protocol: HttpProtocol,
    pub service_name: String,
    /// `OTEL_RESOURCE_ATTRIBUTES` without `service.name`.
    pub resource_attributes: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HttpProtocol {
    #[default]
    Protobuf,
    Json,
}

impl TelemetryConfig {
    pub fn from_env() -> anyhow::Result<Self> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let get = |name: &str| lookup(name).filter(|value| !value.trim().is_empty());

        let mut resource_attributes = get("OTEL_RESOURCE_ATTRIBUTES")
            .map(|value| parse_pairs(&value))
            .unwrap_or_default();
        let attribute_name = resource_attributes
            .iter()
            .find(|(key, _)| key == "service.name")
            .map(|(_, value)| value.clone());
        resource_attributes.retain(|(key, _)| key != "service.name");
        let service_name = get("OTEL_SERVICE_NAME")
            .or(attribute_name)
            .unwrap_or_else(|| DEFAULT_SERVICE_NAME.to_string());

        let disabled =
            get("OTEL_SDK_DISABLED").is_some_and(|value| value.trim().eq_ignore_ascii_case("true"));
        let protocol = match get("OTEL_EXPORTER_OTLP_PROTOCOL").as_deref().map(str::trim) {
            None | Some("http/protobuf") => HttpProtocol::Protobuf,
            Some("http/json") => HttpProtocol::Json,
            Some(other) => bail!(
                "OTEL_EXPORTER_OTLP_PROTOCOL must be `http/protobuf` or `http/json`, got `{other}`"
            ),
        };

        let target = |signal: Signal| -> anyhow::Result<Option<Target>> {
            let exporter_var = format!("OTEL_{}_EXPORTER", signal.name());
            match get(&exporter_var).as_deref().map(str::trim) {
                None | Some("otlp") => {}
                Some("none") => return Ok(None),
                Some(other) => bail!("{exporter_var} must be `otlp` or `none`, got `{other}`"),
            }
            let protocol_var = format!("OTEL_EXPORTER_OTLP_{}_PROTOCOL", signal.name());
            if let Some(value) = get(&protocol_var) {
                if !matches!(value.trim(), "http/protobuf" | "http/json") {
                    bail!("{protocol_var} must be `http/protobuf` or `http/json`, got `{value}`");
                }
            }
            if disabled {
                return Ok(None);
            }
            let endpoint = match get(&format!("OTEL_EXPORTER_OTLP_{}_ENDPOINT", signal.name())) {
                Some(endpoint) => endpoint.trim().to_string(),
                None => match get("OTEL_EXPORTER_OTLP_ENDPOINT") {
                    Some(base) => {
                        format!("{}/{}", base.trim().trim_end_matches('/'), signal.path())
                    }
                    None => return Ok(None),
                },
            };
            let headers = get(&format!("OTEL_EXPORTER_OTLP_{}_HEADERS", signal.name()))
                .or_else(|| get("OTEL_EXPORTER_OTLP_HEADERS"))
                .map(|value| parse_pairs(&value))
                .unwrap_or_default();
            Ok(Some(Target { endpoint, headers }))
        };

        Ok(Self {
            traces: target(Signal::Traces)?,
            logs: target(Signal::Logs)?,
            metrics: target(Signal::Metrics)?,
            protocol,
            service_name,
            resource_attributes,
        })
    }

    pub fn target(&self, signal: Signal) -> Option<&Target> {
        match signal {
            Signal::Traces => self.traces.as_ref(),
            Signal::Logs => self.logs.as_ref(),
            Signal::Metrics => self.metrics.as_ref(),
        }
    }

    /// Settings for the console's browser SDK, or `None` when neither traces
    /// nor logs are exported.
    pub fn browser_settings(&self) -> Option<serde_json::Value> {
        if self.traces.is_none() && self.logs.is_none() {
            return None;
        }
        let attributes: serde_json::Map<String, serde_json::Value> = self
            .resource_attributes
            .iter()
            .map(|(key, value)| (key.clone(), value.clone().into()))
            .collect();
        Some(serde_json::json!({
            "serviceName": format!("{}-ui", self.service_name),
            "serviceVersion": env!("CARGO_PKG_VERSION"),
            "resourceAttributes": attributes,
            "traces": self.traces.is_some(),
            "logs": self.logs.is_some(),
        }))
    }

    fn resource(&self) -> Resource {
        Resource::builder()
            .with_service_name(self.service_name.clone())
            .with_attribute(KeyValue::new("service.version", env!("CARGO_PKG_VERSION")))
            .build()
    }

    fn otlp_protocol(&self) -> Protocol {
        match self.protocol {
            HttpProtocol::Protobuf => Protocol::HttpBinary,
            HttpProtocol::Json => Protocol::HttpJson,
        }
    }
}

/// `key=value` pairs separated by commas, values percent-decoded (W3C baggage
/// format, as used by `OTEL_RESOURCE_ATTRIBUTES` and `OTEL_EXPORTER_OTLP_HEADERS`).
fn parse_pairs(input: &str) -> Vec<(String, String)> {
    input
        .split(',')
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            let key = key.trim();
            if key.is_empty() {
                return None;
            }
            let value = percent_encoding::percent_decode_str(value.trim())
                .decode_utf8()
                .ok()?;
            Some((key.to_string(), value.into_owned()))
        })
        .collect()
}

/// Installed providers; flush them with [`Telemetry::shutdown`] before exit.
#[derive(Default)]
pub struct Telemetry {
    tracer: Option<SdkTracerProvider>,
    logger: Option<SdkLoggerProvider>,
    meter: Option<SdkMeterProvider>,
}

impl Telemetry {
    pub fn shutdown(self) {
        if let Some(provider) = self.tracer {
            let _ = provider.shutdown();
        }
        if let Some(provider) = self.logger {
            let _ = provider.shutdown();
        }
        if let Some(provider) = self.meter {
            let _ = provider.shutdown();
        }
    }
}

/// Installs the global `tracing` subscriber (stderr plus any active OTel
/// signals) and the global tracer, meter, and propagator.
pub fn init(config: &TelemetryConfig) -> anyhow::Result<Telemetry> {
    workbench_adapters::install_crypto_provider();
    let resource = config.resource();
    let protocol = config.otlp_protocol();

    let tracer = config
        .traces
        .as_ref()
        .map(|target| -> anyhow::Result<SdkTracerProvider> {
            let exporter = opentelemetry_otlp::SpanExporter::builder()
                .with_http()
                .with_protocol(protocol)
                .with_endpoint(&target.endpoint)
                .with_headers(headers(target))
                .build()
                .context("failed to build the OTLP span exporter")?;
            Ok(SdkTracerProvider::builder()
                .with_batch_exporter(exporter)
                .with_resource(resource.clone())
                .build())
        })
        .transpose()?;
    let logger = config
        .logs
        .as_ref()
        .map(|target| -> anyhow::Result<SdkLoggerProvider> {
            let exporter = opentelemetry_otlp::LogExporter::builder()
                .with_http()
                .with_protocol(protocol)
                .with_endpoint(&target.endpoint)
                .with_headers(headers(target))
                .build()
                .context("failed to build the OTLP log exporter")?;
            Ok(SdkLoggerProvider::builder()
                .with_batch_exporter(exporter)
                .with_resource(resource.clone())
                .build())
        })
        .transpose()?;
    let meter = config
        .metrics
        .as_ref()
        .map(|target| -> anyhow::Result<SdkMeterProvider> {
            let exporter = opentelemetry_otlp::MetricExporter::builder()
                .with_http()
                .with_protocol(protocol)
                .with_endpoint(&target.endpoint)
                .with_headers(headers(target))
                .build()
                .context("failed to build the OTLP metric exporter")?;
            Ok(SdkMeterProvider::builder()
                .with_periodic_exporter(exporter)
                .with_resource(resource.clone())
                .build())
        })
        .transpose()?;

    global::set_text_map_propagator(TraceContextPropagator::new());
    if let Some(provider) = &tracer {
        global::set_tracer_provider(provider.clone());
    }
    if let Some(provider) = &meter {
        global::set_meter_provider(provider.clone());
    }

    // stdout belongs to the MCP transport; keep logs on stderr.
    let stderr = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_filter(env_filter());
    let spans = tracer.as_ref().map(|provider| {
        tracing_opentelemetry::layer()
            .with_tracer(provider.tracer(SCOPE))
            .with_filter(exporter_safe_filter())
    });
    let logs = logger.as_ref().map(|provider| {
        OpenTelemetryTracingBridge::new(provider).with_filter(exporter_safe_filter())
    });
    tracing_subscriber::registry()
        .with(stderr)
        .with(spans)
        .with(logs)
        .try_init()
        .context("failed to install the tracing subscriber")?;

    Ok(Telemetry {
        tracer,
        logger,
        meter,
    })
}

fn headers(target: &Target) -> HashMap<String, String> {
    target.headers.iter().cloned().collect()
}

fn env_filter() -> EnvFilter {
    EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())
}

pub(crate) fn exporter_safe_filter() -> EnvFilter {
    EXPORTER_TARGETS
        .iter()
        .fold(env_filter(), |filter, target| {
            filter.add_directive(
                format!("{target}=off")
                    .parse()
                    .expect("static directive parses"),
            )
        })
}

/// HTTP server instruments, created once per router.
#[derive(Clone)]
pub struct HttpMetrics {
    duration: Histogram<f64>,
}

impl HttpMetrics {
    pub fn new(meter: &Meter) -> Self {
        Self {
            duration: meter
                .f64_histogram("http.server.request.duration")
                .with_unit("s")
                .with_description("Duration of HTTP server requests.")
                .build(),
        }
    }

    pub fn global() -> Self {
        Self::new(&global::meter(SCOPE))
    }
}

/// Runs each request in a server span that continues an incoming
/// `traceparent`, and records `http.server.request.duration`.
pub async fn instrument_request(
    State(metrics): State<HttpMetrics>,
    request: Request,
    next: Next,
) -> Response {
    if request.uri().path().starts_with("/otlp/") {
        return next.run(request).await;
    }
    let method = request.method().as_str().to_string();
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_string());
    let span = request_span(&method, route.as_deref(), request.uri().path());
    let parent = global::get_text_map_propagator(|propagator| {
        propagator.extract(&HeaderExtractor(request.headers()))
    });
    let _ = span.set_parent(parent);

    let started = Instant::now();
    let response = next.run(request).instrument(span.clone()).await;
    let status = response.status();
    span.record("http.response.status_code", status.as_u16());
    if status.is_server_error() {
        span.record("otel.status_code", "error");
    }

    let mut attributes = vec![
        KeyValue::new("http.request.method", method),
        KeyValue::new("http.response.status_code", i64::from(status.as_u16())),
    ];
    if let Some(route) = route {
        attributes.push(KeyValue::new("http.route", route));
    }
    metrics
        .duration
        .record(started.elapsed().as_secs_f64(), &attributes);
    response
}

fn request_span(method: &str, route: Option<&str>, raw_path: &str) -> tracing::Span {
    // Invite and customer sheet paths carry bearer secrets; record templates only.
    let path = match route {
        Some(route)
            if route.starts_with("/api/invites/") || route.starts_with("/customer/sheets/") =>
        {
            route.to_owned()
        }
        _ if raw_path.starts_with("/customer/sheets/") => "/customer/sheets/{token}".to_owned(),
        _ => raw_path.to_owned(),
    };
    let name = route.map_or_else(|| method.to_owned(), |route| format!("{method} {route}"));
    tracing::info_span!(
        "http.request",
        otel.name = %name,
        otel.kind = "server",
        otel.status_code = tracing::field::Empty,
        http.request.method = %method,
        http.route = route,
        url.path = %path,
        http.response.status_code = tracing::field::Empty,
    )
}

struct HeaderExtractor<'a>(&'a axum::http::HeaderMap);

impl Extractor for HeaderExtractor<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|value| value.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(|name| name.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id};
    use tracing_subscriber::layer::Context;

    struct SpanFields(Arc<Mutex<Vec<String>>>);

    impl Visit for SpanFields {
        fn record_str(&mut self, field: &Field, value: &str) {
            self.0
                .lock()
                .unwrap()
                .push(format!("{}={value}", field.name()));
        }

        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            self.0
                .lock()
                .unwrap()
                .push(format!("{}={value:?}", field.name()));
        }
    }

    struct CaptureSpanFields(Arc<Mutex<Vec<String>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for CaptureSpanFields {
        fn on_new_span(&self, attrs: &Attributes<'_>, _: &Id, _: Context<'_, S>) {
            attrs.record(&mut SpanFields(self.0.clone()));
        }
    }

    #[test]
    fn customer_tokens_are_redacted_from_span_name_and_path() {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(CaptureSpanFields(captured.clone()));
        tracing::subscriber::with_default(subscriber, || {
            let _span = request_span(
                "GET",
                Some("/customer/sheets/{token}"),
                "/customer/sheets/bearer-token-value",
            );
        });
        let fields = captured.lock().unwrap().join(" ");
        assert!(fields.contains("url.path=/customer/sheets/{token}"));
        assert!(fields.contains("otel.name=GET /customer/sheets/{token}"));
        assert!(!fields.contains("bearer-token-value"));
    }

    fn config(vars: &[(&str, &str)]) -> anyhow::Result<TelemetryConfig> {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        TelemetryConfig::from_lookup(|name| vars.get(name).cloned())
    }

    #[test]
    fn no_endpoint_disables_every_signal() {
        let config = config(&[]).unwrap();
        assert_eq!(config.traces, None);
        assert_eq!(config.logs, None);
        assert_eq!(config.metrics, None);
        assert_eq!(config.service_name, "workbench");
    }

    #[test]
    fn base_endpoint_enables_every_signal_with_signal_paths() {
        let config = config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4318/")]).unwrap();
        assert_eq!(
            config.traces.unwrap().endpoint,
            "http://collector:4318/v1/traces"
        );
        assert_eq!(
            config.logs.unwrap().endpoint,
            "http://collector:4318/v1/logs"
        );
        assert_eq!(
            config.metrics.unwrap().endpoint,
            "http://collector:4318/v1/metrics"
        );
    }

    #[test]
    fn signal_endpoint_is_used_as_given() {
        let config = config(&[(
            "OTEL_EXPORTER_OTLP_LOGS_ENDPOINT",
            "https://logs.example.com/ingest",
        )])
        .unwrap();
        assert_eq!(
            config.logs.unwrap().endpoint,
            "https://logs.example.com/ingest"
        );
        assert_eq!(config.traces, None);
    }

    #[test]
    fn exporter_none_switches_a_signal_off() {
        let config = config(&[
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4318"),
            ("OTEL_LOGS_EXPORTER", "none"),
        ])
        .unwrap();
        assert!(config.traces.is_some());
        assert!(config.metrics.is_some());
        assert_eq!(config.logs, None);
    }

    #[test]
    fn sdk_disabled_turns_everything_off() {
        let config = config(&[
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4318"),
            ("OTEL_SDK_DISABLED", "TRUE"),
        ])
        .unwrap();
        assert_eq!(config.traces, None);
        assert_eq!(config.logs, None);
        assert_eq!(config.metrics, None);
    }

    #[test]
    fn grpc_is_refused_with_the_variable_name() {
        let error = config(&[
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4317"),
            ("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc"),
        ])
        .unwrap_err();
        assert!(error.to_string().contains("OTEL_EXPORTER_OTLP_PROTOCOL"));

        let error = config(&[("OTEL_EXPORTER_OTLP_TRACES_PROTOCOL", "grpc")]).unwrap_err();
        assert!(error
            .to_string()
            .contains("OTEL_EXPORTER_OTLP_TRACES_PROTOCOL"));
    }

    #[test]
    fn unknown_exporter_is_refused() {
        let error = config(&[("OTEL_METRICS_EXPORTER", "prometheus")]).unwrap_err();
        assert!(error.to_string().contains("OTEL_METRICS_EXPORTER"));
    }

    #[test]
    fn json_protocol_is_accepted() {
        let config = config(&[("OTEL_EXPORTER_OTLP_PROTOCOL", "http/json")]).unwrap();
        assert_eq!(config.protocol, HttpProtocol::Json);
    }

    #[test]
    fn headers_are_percent_decoded_and_signal_headers_win() {
        let config = config(&[
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4318"),
            (
                "OTEL_EXPORTER_OTLP_HEADERS",
                "authorization=Bearer%20secret, x-tenant=a",
            ),
            ("OTEL_EXPORTER_OTLP_LOGS_HEADERS", "x-tenant=logs"),
        ])
        .unwrap();
        assert_eq!(
            config.traces.unwrap().headers,
            vec![
                ("authorization".to_string(), "Bearer secret".to_string()),
                ("x-tenant".to_string(), "a".to_string()),
            ]
        );
        assert_eq!(
            config.logs.unwrap().headers,
            vec![("x-tenant".to_string(), "logs".to_string())]
        );
    }

    #[test]
    fn service_name_comes_from_variable_then_resource_attributes() {
        let from_attributes = config(&[(
            "OTEL_RESOURCE_ATTRIBUTES",
            "service.name=factory,deployment.environment.name=prod",
        )])
        .unwrap();
        assert_eq!(from_attributes.service_name, "factory");
        assert_eq!(
            from_attributes.resource_attributes,
            vec![(
                "deployment.environment.name".to_string(),
                "prod".to_string()
            )]
        );

        let from_variable = config(&[
            ("OTEL_SERVICE_NAME", "workbench-prod"),
            ("OTEL_RESOURCE_ATTRIBUTES", "service.name=factory"),
        ])
        .unwrap();
        assert_eq!(from_variable.service_name, "workbench-prod");
    }
}
