use std::{collections::BTreeMap, time::Duration};
use workbench_adapters::{DockerSandbox, DockerSandboxConfig};
use workbench_core::ports::{
    Sandbox, SandboxCommand, SandboxError, SandboxFile, SandboxLimits, SandboxRequest,
    SandboxRuntimeMode,
};

#[test]
fn sandbox_network_requires_gateway_and_forge_destinations() {
    let result = DockerSandboxConfig::new(
        "http://docker.internal:2375",
        "runsc",
        SandboxRuntimeMode::Production,
        "registry.example/opencode@sha256:0123456789abcdef",
        "workbench-sandbox",
        ["gateway.internal"],
    );

    assert!(result.is_err());
}

#[tokio::test]
async fn docker_runsc_transfer_timeout_and_cleanup() {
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
    let limits = SandboxLimits::new(
        500,
        512 * 1024 * 1024,
        1024 * 1024 * 1024,
        64,
        Duration::from_nanos(1),
        1024,
        10,
    )
    .unwrap();
    let session = sandbox
        .start(SandboxRequest::new(limits, BTreeMap::new()).unwrap())
        .await
        .unwrap();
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
    let result = sandbox
        .execute(
            &session,
            SandboxCommand::new("opencode", ["run", "--help"]).unwrap(),
        )
        .await;
    assert!(matches!(result, Err(SandboxError::Timeout)));
    sandbox.destroy(session).await.unwrap();
}
