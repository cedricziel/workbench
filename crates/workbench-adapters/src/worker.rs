use async_trait::async_trait;
use reqwest::{Client, StatusCode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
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

    pub fn lease_lost(&self) -> bool {
        matches!(
            self,
            Self::Status(StatusCode::CONFLICT | StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND)
        )
    }
}

#[async_trait]
pub trait WorkerProcessor: Send + Sync {
    /// Process one attempt. Implementations must observe `cancellation` and stop
    /// any spawned work when it is cancelled. The worker waits for a bounded
    /// grace period, then drops this future as a last resort.
    async fn process(
        &self,
        api: WorkerApiClient,
        attempt: Attempt,
        claim: LeaseClaim,
        cancellation: CancellationToken,
    ) -> Result<()>;
}

#[derive(Clone, Copy)]
pub struct WorkerLoopConfig {
    pub heartbeat_interval: Duration,
    pub lease_ttl: Duration,
    pub idle_interval: Duration,
    pub retry_limit: usize,
    pub retry_max_delay: Duration,
    pub processor_shutdown_grace: Duration,
}

impl Default for WorkerLoopConfig {
    fn default() -> Self {
        Self {
            heartbeat_interval: Duration::from_secs(20),
            lease_ttl: Duration::from_secs(90),
            idle_interval: Duration::from_secs(2),
            retry_limit: 5,
            retry_max_delay: Duration::from_secs(5),
            processor_shutdown_grace: Duration::from_secs(10),
        }
    }
}

impl WorkerLoopConfig {
    pub fn validate(&self) -> Result<()> {
        if self.retry_limit == 0 {
            return Err(workbench_core::Error::Config(
                "worker retry limit must be at least 1".into(),
            ));
        }
        if self.lease_ttl.is_zero() {
            return Err(workbench_core::Error::Config(
                "worker lease TTL must be greater than 0".into(),
            ));
        }
        if self.heartbeat_interval.is_zero() {
            return Err(workbench_core::Error::Config(
                "worker heartbeat interval must be greater than 0".into(),
            ));
        }
        Ok(())
    }
}

pub struct WorkerLoop<P> {
    api: WorkerApiClient,
    processor: P,
    config: WorkerLoopConfig,
}

impl<P: WorkerProcessor + 'static> WorkerLoop<P> {
    pub fn new(api: WorkerApiClient, processor: P, config: WorkerLoopConfig) -> Result<Self> {
        config.validate()?;
        Ok(Self {
            api,
            processor,
            config,
        })
    }

    pub async fn run(&self, mut shutdown: watch::Receiver<bool>) -> Result<()> {
        let mut idle_attempt = 0;
        let mut lease_attempt = 0;
        loop {
            if is_shutdown(&shutdown) {
                return Ok(());
            }
            match tokio::select! {
                result = self.api.lease() => result,
                _ = shutdown.changed() => return Ok(()),
            } {
                Ok(Some((attempt, lease))) => {
                    idle_attempt = 0;
                    lease_attempt = 0;
                    self.run_lease(attempt, lease, shutdown.clone()).await?;
                }
                Ok(None) => {
                    idle_attempt += 1;
                    lease_attempt = 0;
                    if wait_or_shutdown(
                        backoff(
                            self.config.idle_interval,
                            self.config.retry_max_delay,
                            idle_attempt,
                        ),
                        &mut shutdown,
                    )
                    .await
                    {
                        return Ok(());
                    }
                }
                Err(error) if error.retryable() && lease_attempt + 1 < self.config.retry_limit => {
                    lease_attempt += 1;
                    if wait_or_shutdown(
                        backoff(
                            self.config.idle_interval,
                            self.config.retry_max_delay,
                            lease_attempt,
                        ),
                        &mut shutdown,
                    )
                    .await
                    {
                        return Ok(());
                    }
                }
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
        let claim = LeaseClaim::from(&lease);
        let cancellation = CancellationToken::new();
        let outcome = {
            let heartbeat = self.heartbeat_driver(claim.clone(), cancellation.clone());
            tokio::pin!(heartbeat);
            let work = self.processor.process(
                self.api.clone(),
                attempt,
                claim.clone(),
                cancellation.clone(),
            );
            tokio::pin!(work);
            let completed = if is_shutdown(&shutdown) {
                None
            } else {
                tokio::select! {
                    result = &mut work => Some(result),
                    _ = &mut heartbeat => None,
                    _ = shutdown.changed() => None,
                }
            };
            if let Some(result) = completed {
                result
            } else {
                cancellation.cancel();
                match tokio::time::timeout(self.config.processor_shutdown_grace, &mut work).await {
                    Ok(result) => result,
                    Err(_) => {
                        tracing::warn!(lease_id = %claim.id, "worker processor did not stop during cancellation grace period");
                        Ok(())
                    }
                }
            }
        };
        cancellation.cancel();
        if let Err(error) = outcome {
            tracing::warn!(error = %error, "worker attempt processing failed");
        }
        match tokio::time::timeout(Duration::from_secs(60), async {
            for attempt in 0..self.config.retry_limit {
                match self.api.release(&claim).await {
                    Ok(_) => return Ok(()),
                    Err(error) if error.lease_lost() => return Ok(()),
                    Err(error) if error.retryable() && attempt + 1 < self.config.retry_limit => {
                        tokio::time::sleep(backoff(
                            self.config.idle_interval,
                            self.config.retry_max_delay,
                            attempt + 1,
                        ))
                        .await;
                    }
                    Err(error) => return Err(workbench_core::Error::Run(error.to_string())),
                }
            }
            Ok(())
        })
        .await
        {
            Ok(result) => result?,
            Err(_) => tracing::warn!(lease_id = %claim.id, "worker lease release timed out"),
        }
        Ok(())
    }

    async fn heartbeat_driver(&self, claim: LeaseClaim, cancellation: CancellationToken) {
        let mut deadline = Instant::now() + self.config.lease_ttl;
        let mut interval = tokio::time::interval(self.config.heartbeat_interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        interval.tick().await;
        loop {
            interval.tick().await;
            let mut failed = 0;
            loop {
                if Instant::now() >= deadline {
                    tracing::warn!(lease_id = %claim.id, "worker lease expired without a successful heartbeat");
                    cancellation.cancel();
                    return;
                }
                match self.api.heartbeat(&claim).await {
                    Ok(_renewed) => {
                        deadline = Instant::now() + self.config.lease_ttl;
                        break;
                    }
                    Err(error) if error.retryable() && failed + 1 < self.config.retry_limit => {
                        failed += 1;
                        let delay = backoff(
                            self.config.idle_interval,
                            self.config.retry_max_delay,
                            failed,
                        );
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if delay >= remaining {
                            tokio::time::sleep(remaining).await;
                            continue;
                        }
                        tokio::time::sleep(delay).await;
                    }
                    Err(error) => {
                        tracing::warn!(error = %error, lease_id = %claim.id, "worker heartbeat failed; abandoning lease");
                        cancellation.cancel();
                        return;
                    }
                }
            }
        }
    }
}

fn is_shutdown(shutdown: &watch::Receiver<bool>) -> bool {
    *shutdown.borrow() || shutdown.has_changed().is_err()
}

async fn wait_or_shutdown(delay: Duration, shutdown: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(delay) => false,
        _ = shutdown.changed() => true,
    }
}

fn backoff(base: Duration, maximum: Duration, attempt: usize) -> Duration {
    let multiplier = 1u32
        .checked_shl(attempt.saturating_sub(1).min(31) as u32)
        .unwrap_or(u32::MAX);
    let cap = base.saturating_mul(multiplier).min(maximum);
    let cap_nanos = cap.as_nanos().min(u64::MAX as u128) as u64;
    let minimum = cap_nanos / 2;
    Duration::from_nanos(fastrand::u64(minimum..=cap_nanos))
}
