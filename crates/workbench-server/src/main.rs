use anyhow::{bail, Context};
use std::net::SocketAddr;
use workbench_server::telemetry::{self, TelemetryConfig};
use workbench_server::{mcp, web, Server};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = TelemetryConfig::from_env()?;
    let telemetry = telemetry::init(&config)?;
    let result = run(&config).await;
    telemetry.shutdown();
    result
}

async fn run(telemetry_config: &TelemetryConfig) -> anyhow::Result<()> {
    let command = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "serve".to_string());
    let server = Server::build()
        .await
        .context("failed to initialize the workbench server")?
        .with_telemetry(telemetry_config);

    match command.as_str() {
        "serve" => {
            server
                .factory
                .recover()
                .await
                .context("failed to recover the workbench server")?;
            server.factory.start_dispatch();
            let addr: SocketAddr = std::env::var("WORKBENCH_ADDR")
                .unwrap_or_else(|_| "127.0.0.1:8787".into())
                .parse()
                .context("WORKBENCH_ADDR must be a socket address, e.g. 127.0.0.1:8787")?;
            web::serve(server.state(), addr).await
        }
        "mcp" => {
            server.factory.start_dispatch();
            mcp::serve_stdio(server.factory.clone(), server.stdio_actor().await?).await
        }
        other => bail!("unknown command `{other}`; expected `serve` or `mcp`"),
    }
}
