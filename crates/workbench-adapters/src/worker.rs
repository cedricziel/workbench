use async_trait::async_trait;
use reqwest::{Client, StatusCode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::time::Duration;
use tokio::sync::watch;
use uuid::Uuid;
use workbench_core::{Attempt, AttemptLease, LeaseClaim, Result};

#[derive(Clone)]
pub struct WorkerApiClient {
    client: Client,
    base_url: String,
    token: String,
}

impl WorkerApiClient {
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Result<Self> {
        let base_url = base_url.into().trim_end_matches('/').to_string();
        let token = token.into();
        if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
            return Err(workbench_core::Error::Config(
                "worker API URL must use http or https".into(),
            ));
        }
        if token.trim().is_empty() {
            return Err(workbench_core::Error::Config(
                "worker token must not be empty".into(),
            ));
        }
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| workbench_core::Error::Config(error.to_string()))?;
        Ok(Self {
            client,
            base_url,
            token,
        })
    }

    pub async fn lease(
        &self,
    ) -> std::result::Result<Option<(Attempt, AttemptLease)>, WorkerApiError> {
        #[derive(Deserialize)]
        struct Response {
            lease: Option<AttemptLease>,
            attempt: Option<Attempt>,
        }

        let response: Response = self.request(self.client.post(self.url("leases"))).await?;
        match (response.lease, response.attempt) {
            (None, None) => Ok(None),
            (Some(lease), Some(attempt)) => Ok(Some((attempt, lease))),
            _ => Err(WorkerApiError::InvalidResponse),
        }
    }

    pub async fn heartbeat(
        &self,
        claim: &LeaseClaim,
    ) -> std::result::Result<AttemptLease, WorkerApiError> {
        #[derive(Serialize)]
        struct Request {
            attempt_id: Uuid,
            fencing_value: i64,
        }
        #[derive(Deserialize)]
        struct Response {
            lease: AttemptLease,
        }

        let response: Response = self
            .request(
                self.client
                    .post(self.url(&format!("leases/{}/heartbeat", claim.id)))
                    .json(&Request {
                        attempt_id: claim.attempt_id,
                        fencing_value: claim.fencing_value,
                    }),
            )
            .await?;
        Ok(response.lease)
    }

    pub async fn report(
        &self,
        claim: &LeaseClaim,
        stage: workbench_core::Stage,
        message: impl Into<String>,
        agent_result: Option<workbench_core::AgentResult>,
        error: Option<String>,
    ) -> std::result::Result<Attempt, WorkerApiError> {
        #[derive(Serialize)]
        struct Request {
            attempt_id: Uuid,
            fencing_value: i64,
            stage: workbench_core::Stage,
            message: String,
            agent_result: Option<workbench_core::AgentResult>,
            error: Option<String>,
        }
        #[derive(Deserialize)]
        struct Response {
            attempt: Attempt,
        }

        let response: Response = self
            .request(
                self.client
                    .post(self.url(&format!("leases/{}/reports", claim.id)))
                    .json(&Request {
                        attempt_id: claim.attempt_id,
                        fencing_value: claim.fencing_value,
                        stage,
                        message: message.into(),
                        agent_result,
                        error,
                    }),
            )
            .await?;
        Ok(response.attempt)
    }

    pub async fn release(&self, claim: &LeaseClaim) -> std::result::Result<bool, WorkerApiError> {
        #[derive(Serialize)]
        struct Request {
            attempt_id: Uuid,
            fencing_value: i64,
        }
        #[derive(Deserialize)]
        struct Response {
            released: bool,
        }

        let response: Response = self
            .request(
                self.client
                    .delete(self.url(&format!("leases/{}", claim.id)))
                    .json(&Request {
                        attempt_id: claim.attempt_id,
                        fencing_value: claim.fencing_value,
                    }),
            )
            .await?;
        Ok(response.released)
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/workers/v1/{path}", self.base_url)
    }

    async fn request<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> std::result::Result<T, WorkerApiError> {
        let response = request
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(WorkerApiError::Transport)?;
        if !response.status().is_success() {
            return Err(WorkerApiError::Status(response.status()));
        }
        response.json().await.map_err(WorkerApiError::Transport)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum WorkerApiError {
    #[error("worker API request failed: {0}")]
    Transport(#[source] reqwest::Error),
    #[error("worker API returned HTTP {0}")]
    Status(StatusCode),
    #[error("worker API returned an invalid response")]
    InvalidResponse,
}

impl WorkerApiError {
    pub fn retryable(&self) -> bool {
        match self {
            Self::Transport(error) => {
                error.is_timeout() || error.is_connect() || error.is_request()
            }
            Self::Status(status) => {
                *status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
            }
            Self::InvalidResponse => false,
        }
    }

    fn lease_lost(&self) -> bool {
        matches!(
            self,
            Self::Status(StatusCode::CONFLICT | StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND)
        )
    }
}

#[async_trait]
pub trait WorkerProcessor: Send + Sync {
    async fn process(
        &self,
        api: WorkerApiClient,
        attempt: Attempt,
        claim: LeaseClaim,
        shutdown: watch::Receiver<bool>,
    ) -> Result<()>;
}

#[derive(Clone, Copy)]
pub struct WorkerLoopConfig {
    pub heartbeat_interval: Duration,
    pub idle_interval: Duration,
}

impl Default for WorkerLoopConfig {
    fn default() -> Self {
        Self {
            heartbeat_interval: Duration::from_secs(20),
            idle_interval: Duration::from_secs(2),
        }
    }
}

pub struct WorkerLoop<P> {
    api: WorkerApiClient,
    processor: P,
    config: WorkerLoopConfig,
}

impl<P: WorkerProcessor + 'static> WorkerLoop<P> {
    pub fn new(api: WorkerApiClient, processor: P, config: WorkerLoopConfig) -> Self {
        Self {
            api,
            processor,
            config,
        }
    }

    pub async fn run(&self, mut shutdown: watch::Receiver<bool>) -> Result<()> {
        loop {
            if *shutdown.borrow() {
                return Ok(());
            }
            match self.api.lease().await {
                Ok(Some((attempt, lease))) => {
                    self.run_lease(attempt, lease, shutdown.clone()).await?;
                }
                Ok(None) => tokio::select! {
                    _ = tokio::time::sleep(self.config.idle_interval) => {}
                    _ = shutdown.changed() => return Ok(()),
                },
                Err(error) if error.retryable() => tokio::select! {
                    _ = tokio::time::sleep(self.config.idle_interval) => {}
                    _ = shutdown.changed() => return Ok(()),
                },
                Err(error) => return Err(workbench_core::Error::Run(error.to_string())),
            }
        }
    }

    async fn run_lease(
        &self,
        attempt: Attempt,
        lease: AttemptLease,
        mut shutdown: watch::Receiver<bool>,
    ) -> Result<()> {
        let claim = LeaseClaim {
            id: lease.id,
            attempt_id: lease.attempt_id,
            worker_id: lease.worker_id,
            fencing_value: lease.fencing_value,
        };
        let (lease_lost_tx, mut lease_lost_rx) = watch::channel(false);
        let outcome = {
            let heartbeat = self.heartbeat_driver(claim.clone(), lease_lost_tx);
            tokio::pin!(heartbeat);
            let work =
                self.processor
                    .process(self.api.clone(), attempt, claim.clone(), shutdown.clone());
            tokio::pin!(work);
            if *shutdown.borrow() {
                Ok(())
            } else {
                tokio::select! {
                    result = &mut work => result,
                    _ = &mut heartbeat => Ok(()),
                    _ = lease_lost_rx.changed() => Ok(()),
                    _ = shutdown.changed() => Ok(()),
                }
            }
        };
        if let Err(error) = outcome {
            tracing::warn!(error = %error, "worker attempt processing failed");
        }
        match self.api.release(&claim).await {
            Ok(_) => Ok(()),
            Err(error) if error.lease_lost() || error.retryable() => Ok(()),
            Err(error) => Err(workbench_core::Error::Run(error.to_string())),
        }
    }

    async fn heartbeat_driver(&self, claim: LeaseClaim, lost: watch::Sender<bool>) {
        let mut interval = tokio::time::interval(self.config.heartbeat_interval);
        interval.tick().await;
        loop {
            interval.tick().await;
            match self.api.heartbeat(&claim).await {
                Ok(_) => {}
                Err(error) if error.lease_lost() => {
                    let _ = lost.send(true);
                    return;
                }
                Err(error) if error.retryable() => {
                    tracing::warn!(error = %error, "worker heartbeat will retry");
                }
                Err(error) => {
                    tracing::error!(error = %error, "worker heartbeat stopped");
                    let _ = lost.send(true);
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        extract::State,
        http::{HeaderMap, StatusCode},
        routing::{delete, post},
        Json, Router,
    };
    use serde_json::{json, Value};
    use std::{
        net::SocketAddr,
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
    };
    use tokio::net::TcpListener;
    use workbench_core::Project;

    struct MockState {
        attempt: Attempt,
        lease: AttemptLease,
        released: AtomicBool,
        lease_available: AtomicBool,
    }

    async fn start_server(state: Arc<MockState>) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let app = Router::new()
            .route("/api/workers/v1/leases", post(lease))
            .route("/api/workers/v1/leases/{id}/heartbeat", post(heartbeat))
            .route("/api/workers/v1/leases/{id}", delete(release))
            .with_state(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (address, task)
    }

    async fn lease(
        State(state): State<Arc<MockState>>,
        headers: HeaderMap,
    ) -> (StatusCode, Json<Value>) {
        if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer secret") {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"error":"unauthorized"})),
            );
        }
        let body = if state.lease_available.swap(false, Ordering::SeqCst) {
            json!({"lease": state.lease, "attempt": state.attempt})
        } else {
            json!({"lease": null, "attempt": null})
        };
        (StatusCode::OK, Json(body))
    }

    async fn heartbeat(_: State<Arc<MockState>>) -> (StatusCode, Json<Value>) {
        (StatusCode::CONFLICT, Json(json!({"error": "lease lost"})))
    }

    async fn release(State(state): State<Arc<MockState>>) -> Json<Value> {
        state.released.store(true, Ordering::SeqCst);
        Json(json!({"released": true}))
    }

    fn mock_state(lease_available: bool) -> Arc<MockState> {
        let project = Project::new("worker", "Worker", "file:///worker");
        let attempt = Attempt::new(&project, "worker runtime test");
        let lease = AttemptLease {
            id: Uuid::new_v4(),
            attempt_id: attempt.id,
            worker_id: Uuid::new_v4(),
            fencing_value: 1,
            expires_at: chrono::Utc::now() + chrono::Duration::seconds(90),
            released_at: None,
        };
        Arc::new(MockState {
            attempt,
            lease,
            released: AtomicBool::new(false),
            lease_available: AtomicBool::new(lease_available),
        })
    }

    struct PendingProcessor(Arc<AtomicBool>);

    #[async_trait]
    impl WorkerProcessor for PendingProcessor {
        async fn process(
            &self,
            _: WorkerApiClient,
            _: Attempt,
            _: LeaseClaim,
            _: watch::Receiver<bool>,
        ) -> Result<()> {
            struct DropSignal(Arc<AtomicBool>);
            impl Drop for DropSignal {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::SeqCst);
                }
            }
            let _signal = DropSignal(Arc::clone(&self.0));
            std::future::pending().await
        }
    }

    async fn run_worker(conflict: bool, shutdown_first: bool) {
        let state = mock_state(true);
        let (address, task) = start_server(Arc::clone(&state)).await;
        let api = WorkerApiClient::new(format!("http://{address}"), "secret").unwrap();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let stopped = Arc::new(AtomicBool::new(false));
        let interval = if conflict {
            Duration::from_millis(10)
        } else {
            Duration::from_secs(30)
        };
        let worker = WorkerLoop::new(
            api,
            PendingProcessor(Arc::clone(&stopped)),
            WorkerLoopConfig {
                heartbeat_interval: interval,
                ..WorkerLoopConfig::default()
            },
        );
        let run = tokio::spawn(async move { worker.run(shutdown_rx).await });
        if shutdown_first {
            tokio::time::sleep(Duration::from_millis(30)).await;
        } else {
            tokio::time::timeout(Duration::from_secs(2), async {
                while !state.released.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
        }
        shutdown_tx.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(2), run)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(stopped.load(Ordering::SeqCst) && state.released.load(Ordering::SeqCst));
        task.abort();
    }

    #[tokio::test]
    async fn client_authenticates_and_decodes_empty_queue() {
        crate::install_crypto_provider();
        let state = mock_state(false);
        let (address, task) = start_server(Arc::clone(&state)).await;
        let client = WorkerApiClient::new(format!("http://{address}"), "secret").unwrap();
        assert!(client.lease().await.unwrap().is_none());
        task.abort();
        assert!(WorkerApiError::Status(StatusCode::SERVICE_UNAVAILABLE).retryable());
        assert!(!WorkerApiError::Status(StatusCode::BAD_REQUEST).retryable());
    }

    #[tokio::test]
    async fn shutdown_and_lease_loss_cancel_work_and_release_the_lease() {
        crate::install_crypto_provider();
        run_worker(false, true).await;
        run_worker(true, false).await;
    }
}
