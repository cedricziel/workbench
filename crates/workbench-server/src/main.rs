use anyhow::{bail, Context};
use std::net::SocketAddr;
use workbench_server::{mcp, web, Server};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // stdout belongs to the MCP transport; keep logs on stderr.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let command = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "serve".to_string());
    let server = Server::build()
        .await
        .context("failed to initialize the workbench server")?;

    match command.as_str() {
        "serve" => {
            let addr: SocketAddr = std::env::var("WORKBENCH_ADDR")
                .unwrap_or_else(|_| "127.0.0.1:8787".into())
                .parse()
                .context("WORKBENCH_ADDR must be a socket address, e.g. 127.0.0.1:8787")?;
            web::serve(server.state(), addr).await
        }
        "mcp" => mcp::serve_stdio(server.factory).await,
        other => bail!("unknown command `{other}`; expected `serve` or `mcp`"),
    }
}
