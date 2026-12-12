use async_trait::async_trait;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{watch, Notify},
};
use uuid::Uuid;
use workbench_adapters::{
    install_crypto_provider, WorkerApiClient, WorkerLoop, WorkerLoopConfig, WorkerProcessor,
};
use workbench_core::{Attempt, AttemptLease, LeaseClaim, Project, Result, Stage};

struct MockState {
    attempt: Attempt,
    lease: AttemptLease,
    available: AtomicBool,
    lease_calls: AtomicUsize,
    lease_script: Mutex<VecDeque<StatusCode>>,
    release_script: Mutex<VecDeque<StatusCode>>,
    heartbeat_status: AtomicU16,
    heartbeat_calls: AtomicUsize,
    release_calls: AtomicUsize,
    report_calls: AtomicUsize,
    calls_changed: Notify,
    request_bodies: Mutex<Vec<(String, Value)>>,
}

impl MockState {
    fn new(available: bool) -> Arc<Self> {
        let project = Project::new("worker", "Worker", "file:///worker");
        let attempt = Attempt::new(&project, "worker runtime test");
        let lease = AttemptLease {
            id: Uuid::new_v4(),
            attempt_id: attempt.id,
            worker_id: Uuid::new_v4(),
            fencing_value: 7,
            expires_at: chrono::Utc::now() + chrono::Duration::seconds(90),
            released_at: None,
        };
        Arc::new(Self {
            attempt,
            lease,
            available: AtomicBool::new(available),
            lease_calls: AtomicUsize::new(0),
            lease_script: Mutex::new(VecDeque::new()),
            release_script: Mutex::new(VecDeque::new()),
            heartbeat_status: AtomicU16::new(StatusCode::OK.as_u16()),
            heartbeat_calls: AtomicUsize::new(0),
            release_calls: AtomicUsize::new(0),
            report_calls: AtomicUsize::new(0),
            calls_changed: Notify::new(),
            request_bodies: Mutex::new(Vec::new()),
        })
    }

    fn record_body(&self, route: &str, body: Value) {
        self.request_bodies
            .lock()
            .unwrap()
            .push((route.to_string(), body));
    }
}

async fn start_server(state: Arc<MockState>) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let app = routes(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (address, task)
}

fn routes(state: Arc<MockState>) -> Router {
    Router::new()
        .route("/api/workers/v1/leases", post(lease))
        .route("/api/workers/v1/leases/{id}/heartbeat", post(heartbeat))
        .route("/api/workers/v1/leases/{id}/reports", post(report))
        .route("/api/workers/v1/leases/{id}", delete(release))
        .with_state(state)
}

fn authorized(headers: &HeaderMap) {
    assert_eq!(headers.get("authorization").unwrap(), "Bearer secret");
}

async fn lease(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
) -> (StatusCode, Json<Value>) {
    authorized(&headers);
    state.lease_calls.fetch_add(1, Ordering::SeqCst);
    state.calls_changed.notify_one();
    if let Some(status) = state.lease_script.lock().unwrap().pop_front() {
        return (status, Json(json!({"error":"scripted"})));
    }
    let body = if state.available.swap(false, Ordering::SeqCst) {
        json!({"lease": state.lease, "attempt": state.attempt})
    } else {
        json!({"lease": null, "attempt": null})
    };
    (StatusCode::OK, Json(body))
}

async fn heartbeat(
    State(state): State<Arc<MockState>>,
    Path(_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    authorized(&headers);
    state.record_body("heartbeat", body);
    state.heartbeat_calls.fetch_add(1, Ordering::SeqCst);
    state.calls_changed.notify_one();
    let status = StatusCode::from_u16(state.heartbeat_status.load(Ordering::SeqCst)).unwrap();
    if status.is_success() {
        (status, Json(json!({"lease": state.lease})))
    } else {
        (status, Json(json!({"error":"scripted"})))
    }
}

async fn report(
    State(state): State<Arc<MockState>>,
    Path(_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    authorized(&headers);
    state.record_body("report", body);
    state.report_calls.fetch_add(1, Ordering::SeqCst);
    (StatusCode::OK, Json(json!({"attempt": state.attempt})))
}

async fn release(
    State(state): State<Arc<MockState>>,
    Path(_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    authorized(&headers);
    state.record_body("release", body);
    state.release_calls.fetch_add(1, Ordering::SeqCst);
    state.calls_changed.notify_one();
    if let Some(status) = state.release_script.lock().unwrap().pop_front() {
        return (status, Json(json!({"error":"scripted"})));
    }
    (StatusCode::OK, Json(json!({"released": true})))
}

fn config() -> WorkerLoopConfig {
    WorkerLoopConfig {
        heartbeat_interval: Duration::from_secs(30),
        lease_ttl: Duration::from_secs(90),
        idle_interval: Duration::from_millis(40),
        retry_limit: 5,
        retry_max_delay: Duration::from_millis(120),
        processor_shutdown_grace: Duration::from_secs(10),
    }
}

fn client(address: SocketAddr) -> WorkerApiClient {
    WorkerApiClient::new(format!("http://{address}"), "secret").unwrap()
}

#[test]
fn worker_config_rejects_a_zero_retry_limit() {
    let mut worker_config = config();
    worker_config.retry_limit = 0;
    assert!(WorkerLoop::new(
        client("127.0.0.1:1".parse().unwrap()),
        PendingProcessor::default(),
        worker_config,
    )
    .is_err());
}

async fn wait_for_calls(state: &MockState, calls: usize) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while state.lease_calls.load(Ordering::SeqCst) < calls {
            state.calls_changed.notified().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn lease_loop_recovers_from_503_and_429_with_bounded_backoff() {
    install_crypto_provider();
    let state = MockState::new(false);
    *state.lease_script.lock().unwrap() = VecDeque::from([
        StatusCode::SERVICE_UNAVAILABLE,
        StatusCode::TOO_MANY_REQUESTS,
    ]);
    let (address, server) = start_server(Arc::clone(&state)).await;
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let worker = WorkerLoop::new(client(address), PendingProcessor::default(), config()).unwrap();
    let run = tokio::spawn(async move { worker.run(shutdown_rx).await });
    wait_for_calls(&state, 3).await;
    shutdown_tx.send(true).unwrap();
    run.await.unwrap().unwrap();
    assert_eq!(state.lease_calls.load(Ordering::SeqCst), 3);
    server.abort();
}

#[tokio::test]
async fn lease_loop_recovers_after_a_connection_error() {
    install_crypto_provider();
    let state = MockState::new(false);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let accepted = Arc::new(Notify::new());
    let accepted_server = Arc::clone(&accepted);
    let router_state = Arc::clone(&state);
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        drop(stream);
        accepted_server.notify_one();
        axum::serve(listener, routes(router_state)).await.unwrap();
    });
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let worker = WorkerLoop::new(client(address), PendingProcessor::default(), config()).unwrap();
    let run = tokio::spawn(async move { worker.run(shutdown_rx).await });
    tokio::time::timeout(Duration::from_secs(2), accepted.notified())
        .await
        .unwrap();
    wait_for_calls(&state, 1).await;
    shutdown_tx.send(true).unwrap();
    run.await.unwrap().unwrap();
    assert_eq!(state.lease_calls.load(Ordering::SeqCst), 1);
    server.abort();
}

#[tokio::test]
async fn lease_loop_does_not_retry_401_or_409() {
    install_crypto_provider();
    for status in [StatusCode::UNAUTHORIZED, StatusCode::CONFLICT] {
        let state = MockState::new(false);
        state.lease_script.lock().unwrap().push_back(status);
        let (address, server) = start_server(Arc::clone(&state)).await;
        let worker =
            WorkerLoop::new(client(address), PendingProcessor::default(), config()).unwrap();
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        assert!(worker.run(shutdown_rx).await.is_err());
        assert_eq!(state.lease_calls.load(Ordering::SeqCst), 1);
        server.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn empty_queue_uses_a_backoff_before_the_next_lease() {
    install_crypto_provider();
    let state = MockState::new(false);
    let (address, server) = start_server(Arc::clone(&state)).await;
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut worker_config = config();
    worker_config.idle_interval = Duration::from_millis(100);
    let worker =
        WorkerLoop::new(client(address), PendingProcessor::default(), worker_config).unwrap();
    let run = tokio::spawn(async move { worker.run(shutdown_rx).await });
    while state.lease_calls.load(Ordering::SeqCst) < 1 {
        state.calls_changed.notified().await;
    }
    tokio::time::advance(Duration::from_millis(25)).await;
    tokio::task::yield_now().await;
    assert_eq!(state.lease_calls.load(Ordering::SeqCst), 1);
    tokio::time::advance(Duration::from_millis(100)).await;
    while state.lease_calls.load(Ordering::SeqCst) < 2 {
        state.calls_changed.notified().await;
    }
    shutdown_tx.send(true).unwrap();
    run.await.unwrap().unwrap();
    assert_eq!(state.lease_calls.load(Ordering::SeqCst), 2);
    server.abort();
}

#[derive(Default)]
struct PendingProcessor {
    started: Option<Arc<Notify>>,
    cancelled: Option<Arc<AtomicBool>>,
    cancellation_observed: Option<Arc<Notify>>,
    dropped: Option<Arc<AtomicBool>>,
}

struct CompleteProcessor;

#[async_trait]
impl WorkerProcessor for CompleteProcessor {
    async fn process(
        &self,
        _: WorkerApiClient,
        _: Attempt,
        _: LeaseClaim,
        _: tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        Ok(())
    }
}

#[async_trait]
impl WorkerProcessor for PendingProcessor {
    async fn process(
        &self,
        _: WorkerApiClient,
        _: Attempt,
        _: LeaseClaim,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        struct RecordDrop(Option<Arc<AtomicBool>>, bool);
        impl Drop for RecordDrop {
            fn drop(&mut self) {
                if !self.1 {
                    if let Some(dropped) = &self.0 {
                        dropped.store(true, Ordering::SeqCst);
                    }
                }
            }
        }
        let mut drop_signal = RecordDrop(self.dropped.clone(), false);
        if let Some(started) = &self.started {
            started.notify_one();
        }
        cancellation.cancelled().await;
        if let Some(cancelled) = &self.cancelled {
            cancelled.store(true, Ordering::SeqCst);
        }
        if let Some(observed) = &self.cancellation_observed {
            observed.notify_one();
        }
        drop_signal.1 = true;
        Ok(())
    }
}

#[tokio::test]
async fn shutdown_cancellation_is_observed_before_the_lease_is_released() {
    install_crypto_provider();
    let state = MockState::new(true);
    let (address, server) = start_server(Arc::clone(&state)).await;
    let started = Arc::new(Notify::new());
    let cancelled = Arc::new(AtomicBool::new(false));
    let dropped = Arc::new(AtomicBool::new(false));
    let processor = PendingProcessor {
        started: Some(Arc::clone(&started)),
        cancelled: Some(Arc::clone(&cancelled)),
        cancellation_observed: None,
        dropped: Some(Arc::clone(&dropped)),
    };
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let worker = WorkerLoop::new(client(address), processor, config()).unwrap();
    let run = tokio::spawn(async move { worker.run(shutdown_rx).await });
    tokio::time::timeout(Duration::from_secs(2), started.notified())
        .await
        .unwrap();
    drop(shutdown_tx);
    run.await.unwrap().unwrap();
    assert!(cancelled.load(Ordering::SeqCst));
    assert!(!dropped.load(Ordering::SeqCst));
    assert_eq!(state.release_calls.load(Ordering::SeqCst), 1);
    server.abort();
}

struct IgnoresCancellation {
    started: Arc<Notify>,
    dropped: Arc<AtomicBool>,
}

#[async_trait]
impl WorkerProcessor for IgnoresCancellation {
    async fn process(
        &self,
        _: WorkerApiClient,
        _: Attempt,
        _: LeaseClaim,
        _: tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        struct RecordDrop(Arc<AtomicBool>, bool);
        impl Drop for RecordDrop {
            fn drop(&mut self) {
                if !self.1 {
                    self.0.store(true, Ordering::SeqCst);
                }
            }
        }
        let _record_drop = RecordDrop(Arc::clone(&self.dropped), false);
        self.started.notify_one();
        std::future::pending().await
    }
}

#[tokio::test]
async fn processor_ignoring_cancellation_is_dropped_after_the_grace_period() {
    install_crypto_provider();
    let state = MockState::new(true);
    let (address, server) = start_server(Arc::clone(&state)).await;
    let started = Arc::new(Notify::new());
    let dropped = Arc::new(AtomicBool::new(false));
    let processor = IgnoresCancellation {
        started: Arc::clone(&started),
        dropped: Arc::clone(&dropped),
    };
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut worker_config = config();
    worker_config.processor_shutdown_grace = Duration::from_millis(20);
    let worker = WorkerLoop::new(client(address), processor, worker_config).unwrap();
    let run = tokio::spawn(async move { worker.run(shutdown_rx).await });
    tokio::time::timeout(Duration::from_secs(2), started.notified())
        .await
        .unwrap();
    drop(shutdown_tx);
    run.await.unwrap().unwrap();
    assert!(dropped.load(Ordering::SeqCst));
    assert_eq!(state.release_calls.load(Ordering::SeqCst), 1);
    server.abort();
}

#[tokio::test]
async fn heartbeat_failure_until_expiry_cancels_processing() {
    install_crypto_provider();
    let state = MockState::new(true);
    state
        .heartbeat_status
        .store(StatusCode::SERVICE_UNAVAILABLE.as_u16(), Ordering::SeqCst);
    let (address, server) = start_server(Arc::clone(&state)).await;
    let started = Arc::new(Notify::new());
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancellation_observed = Arc::new(Notify::new());
    let dropped = Arc::new(AtomicBool::new(false));
    let processor = PendingProcessor {
        started: Some(Arc::clone(&started)),
        cancelled: Some(Arc::clone(&cancelled)),
        cancellation_observed: Some(Arc::clone(&cancellation_observed)),
        dropped: Some(Arc::clone(&dropped)),
    };
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut worker_config = config();
    worker_config.heartbeat_interval = Duration::from_millis(20);
    worker_config.lease_ttl = Duration::from_millis(170);
    worker_config.retry_limit = 20;
    worker_config.retry_max_delay = Duration::from_millis(50);
    let worker = WorkerLoop::new(client(address), processor, worker_config).unwrap();
    let run = tokio::spawn(async move { worker.run(shutdown_rx).await });
    tokio::time::timeout(Duration::from_secs(2), started.notified())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), cancellation_observed.notified())
        .await
        .unwrap();
    drop(shutdown_tx);
    run.await.unwrap().unwrap();
    assert!(!dropped.load(Ordering::SeqCst));
    assert!(state.heartbeat_calls.load(Ordering::SeqCst) >= 2);
    assert_eq!(state.release_calls.load(Ordering::SeqCst), 1);
    server.abort();
}

#[tokio::test]
async fn mutation_requests_include_attempt_and_fencing_identity() {
    install_crypto_provider();
    let state = MockState::new(true);
    let (address, server) = start_server(Arc::clone(&state)).await;
    let api = client(address);
    let claim = LeaseClaim::from(&state.lease);
    api.heartbeat(&claim).await.unwrap();
    api.report(&claim, Stage::Specifying, "started", None, None)
        .await
        .unwrap();
    api.release(&claim).await.unwrap();
    assert_eq!(state.heartbeat_calls.load(Ordering::SeqCst), 1);
    assert_eq!(state.report_calls.load(Ordering::SeqCst), 1);
    assert_eq!(state.release_calls.load(Ordering::SeqCst), 1);
    let bodies = state.request_bodies.lock().unwrap();
    assert_eq!(bodies.len(), 3);
    for (route, body) in bodies.iter() {
        assert_eq!(
            body["attempt_id"],
            state.lease.attempt_id.to_string(),
            "{route}"
        );
        assert_eq!(body["fencing_value"], state.lease.fencing_value, "{route}");
    }
    server.abort();
}

#[tokio::test]
async fn worker_release_retries_retryable_errors() {
    install_crypto_provider();
    let state = MockState::new(true);
    *state.release_script.lock().unwrap() = VecDeque::from([
        StatusCode::SERVICE_UNAVAILABLE,
        StatusCode::TOO_MANY_REQUESTS,
    ]);
    let (address, server) = start_server(Arc::clone(&state)).await;
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let worker = WorkerLoop::new(client(address), CompleteProcessor, config()).unwrap();
    let run = tokio::spawn(async move { worker.run(shutdown_rx).await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while state.release_calls.load(Ordering::SeqCst) < 3 {
            state.calls_changed.notified().await;
        }
    })
    .await
    .unwrap();
    shutdown_tx.send(true).unwrap();
    run.await.unwrap().unwrap();
    assert_eq!(state.release_calls.load(Ordering::SeqCst), 3);
    server.abort();
}
