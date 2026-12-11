use reqwest::Url;
use std::{collections::BTreeMap, time::Duration};
use workbench_adapters::{DockerSandbox, DockerSandboxConfig};
use workbench_core::ports::{
    Sandbox, SandboxCommand, SandboxError, SandboxFile, SandboxLimits, SandboxRequest,
    SandboxRuntimeMode,
};

#[test]
fn sandbox_config_requires_two_allowed_destinations() {
    let result = DockerSandboxConfig::new(
        "http://docker.internal:2375",
        "runsc",
        SandboxRuntimeMode::Production,
        &format!("registry.example/opencode@sha256:{}", "a".repeat(64)),
        "workbench-sandbox",
        ["gateway.internal"],
    );

    assert!(result.is_err());
}

struct CleanupGuard {
    sandbox: DockerSandbox,
    session: Option<workbench_core::ports::SandboxSession>,
}

impl CleanupGuard {
    async fn destroy(&mut self) {
        if let Some(session) = self.session.take() {
            self.sandbox.destroy(session).await.unwrap();
        }
    }
}

impl Drop for CleanupGuard {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            let sandbox = self.sandbox.clone();
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move {
                    let _ = sandbox.destroy(session).await;
                });
            }
        }
    }
}

#[tokio::test]
#[ignore = "requires Docker with the configured runsc runtime"]
async fn docker_runsc_transfer_limits_timeout_and_cleanup() {
    if std::env::var("WORKBENCH_DOCKER_INTEGRATION").as_deref() != Ok("1") {
        eprintln!("skipped: set WORKBENCH_DOCKER_INTEGRATION=1 to use Docker and gVisor");
        return;
    }
    let env = |name| std::env::var(name).unwrap_or_else(|_| panic!("{name} is required"));
    let config = DockerSandboxConfig::new(
        &env("WORKBENCH_DOCKER_API_URL"),
        "runsc",
        SandboxRuntimeMode::Production,
        &env("WORKBENCH_SANDBOX_IMAGE"),
        &env("WORKBENCH_SANDBOX_NETWORK"),
        env("WORKBENCH_SANDBOX_ALLOWED_DESTINATIONS")
            .split(',')
            .map(str::to_owned),
    )
    .unwrap();
    let sandbox = DockerSandbox::new(config).unwrap();
    sandbox.check_runtime().await.unwrap();
    let limits = SandboxLimits::new(
        500,
        512 * 1024 * 1024,
        1024 * 1024 * 1024,
        64,
        Duration::from_secs(30),
        1024,
        10,
    )
    .unwrap();
    let endpoint = Url::parse(&env("WORKBENCH_DOCKER_API_URL")).unwrap();
    let mut list_url = endpoint.clone();
    list_url
        .path_segments_mut()
        .unwrap()
        .extend(["v1.45", "containers", "json"]);
    list_url
        .query_pairs_mut()
        .append_pair("all", "true")
        .append_pair(
            "filters",
            &serde_json::json!({"label":["workbench.sandbox=true"]}).to_string(),
        );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let before: Vec<serde_json::Value> = client
        .get(list_url.clone())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let before_ids = before
        .iter()
        .filter_map(|container| container["Id"].as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let session = sandbox
        .start(SandboxRequest::new(limits, BTreeMap::new()).unwrap())
        .await
        .unwrap();
    let mut cleanup = CleanupGuard {
        sandbox: sandbox.clone(),
        session: Some(session.clone()),
    };
    let containers: Vec<serde_json::Value> = client
        .get(list_url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let container_id = containers
        .iter()
        .find(|container| {
            !before_ids.contains(container["Id"].as_str().unwrap_or_default())
                && container["Names"].as_array().is_some_and(|names| {
                    names.iter().any(|name| {
                        name.as_str()
                            .unwrap_or_default()
                            .starts_with("/workbench-sandbox-")
                    })
                })
        })
        .and_then(|container| container["Id"].as_str())
        .expect("created sandbox container is listed")
        .to_owned();
    let mut inspect_url = endpoint.clone();
    inspect_url
        .path_segments_mut()
        .unwrap()
        .extend(["v1.45", "containers", &container_id, "json"]);
    let inspected: serde_json::Value = client
        .get(inspect_url.clone())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(inspected["HostConfig"]["Memory"], 512 * 1024 * 1024_u64);
    let file = SandboxFile::new("input.txt", b"sandbox transfer".to_vec()).unwrap();
    sandbox.transfer(&session, &[file]).await.unwrap();
    let output = sandbox.collect(&session).await.unwrap();
    assert_eq!(
        output
            .files
            .iter()
            .find(|file| file.path().to_string_lossy() == "input.txt")
            .unwrap()
            .contents(),
        b"sandbox transfer"
    );
    cleanup.destroy().await;
    assert_eq!(
        client.get(inspect_url).send().await.unwrap().status(),
        reqwest::StatusCode::NOT_FOUND
    );

    let timeout_session = sandbox
        .start(
            SandboxRequest::new(
                SandboxLimits::new(
                    500,
                    512 * 1024 * 1024,
                    1024 * 1024 * 1024,
                    64,
                    Duration::from_nanos(1),
                    1024,
                    10,
                )
                .unwrap(),
                BTreeMap::new(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let mut timeout_cleanup = CleanupGuard {
        sandbox: sandbox.clone(),
        session: Some(timeout_session.clone()),
    };
    assert!(matches!(
        sandbox
            .execute(
                &timeout_session,
                SandboxCommand::new("opencode", ["--version"]).unwrap(),
            )
            .await,
        Err(SandboxError::Timeout)
    ));
    timeout_cleanup.destroy().await;
}
