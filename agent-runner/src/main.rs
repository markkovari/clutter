mod nats_client;
mod pipeline;
mod state;

use anyhow::{Context, Result};
use tracing::{error, info};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let config = pipeline::Config::from_env()?;
    info!(agent = %config.agent_id, task = %config.task_description, "Agent runner starting");

    if let Err(e) = pipeline::run(config).await {
        error!("Pipeline failed: {e:#}");
        std::process::exit(1);
    }

    Ok(())
}
