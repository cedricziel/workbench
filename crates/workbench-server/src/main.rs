use anyhow::{bail, Context};
use std::net::SocketAddr;
use std::path::PathBuf;
use workbench_server::{build_factory, mcp, web, web::AppState};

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
    let data_dir =
        PathBuf::from(std::env::var("WORKBENCH_DATA_DIR").unwrap_or_else(|_| ".workbench".into()));
    let factory = build_factory(&data_dir)?;

    match command.as_str() {
        "serve" => {
            let addr: SocketAddr = std::env::var("WORKBENCH_ADDR")
                .unwrap_or_else(|_| "127.0.0.1:8787".into())
                .parse()
                .context("WORKBENCH_ADDR must be a socket address, e.g. 127.0.0.1:8787")?;
            web::serve(
                AppState {
                    factory,
                    apps_dir: data_dir.join("apps"),
                },
                addr,
            )
            .await
        }
        "mcp" => mcp::serve_stdio(factory).await,
        other => bail!("unknown command `{other}`; expected `serve` or `mcp`"),
    }
}
