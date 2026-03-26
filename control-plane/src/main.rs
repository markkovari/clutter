mod docker;
mod state;

use anyhow::Result;
use clap::Parser;
use std::time::Duration;
use tracing::{error, info, warn};

use crate::docker::AgentContainer;
use crate::state::{AgentStatus, StepStatus};

#[derive(Parser)]
#[command(name = "clutter", about = "Parallel Agent Orchestration Control Plane")]
struct Cli {
    /// Docker image to use for the agent container
    #[arg(long, default_value = "clutter-agent:latest")]
    image: String,

    /// Git repository URL for the agent to clone
    #[arg(long)]
    repo: String,

    /// Container name
    #[arg(long, default_value = "clutter-agent-1")]
    name: String,

    /// Poll interval in seconds
    #[arg(long, default_value = "2")]
    poll_interval: u64,

    /// Volume mounts (host:container format, can be repeated)
    #[arg(long, short = 'v')]
    volume: Vec<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info".into()),
        )
        .init();

    let cli = Cli::parse();

    info!(image = %cli.image, repo = %cli.repo, "Starting agent");

    let container = AgentContainer::start(&cli.image, &cli.repo, &cli.name, &cli.volume).await?;

    let result = poll_loop(&container, Duration::from_secs(cli.poll_interval)).await;

    // Always attempt cleanup
    if let Err(e) = container.cleanup().await {
        warn!("Cleanup failed: {e}");
    }

    result
}

async fn poll_loop(container: &AgentContainer, interval: Duration) -> Result<()> {
    let mut last_step_count = 0;

    loop {
        tokio::time::sleep(interval).await;

        let running = container.is_running().await.unwrap_or(false);

        match container.read_state().await {
            Ok(Some(state)) => {
                // Print new steps since last poll
                for step in state.steps.iter().skip(last_step_count) {
                    let icon = match step.status {
                        StepStatus::Success => "+",
                        StepStatus::Failed => "!",
                        StepStatus::Running => ">",
                        StepStatus::Skipped => "-",
                        StepStatus::Pending => ".",
                    };
                    let error_suffix = step
                        .error
                        .as_deref()
                        .map(|e| format!(" -- {e}"))
                        .unwrap_or_default();
                    let duration_suffix = step
                        .duration_secs
                        .map(|d| format!(" ({d:.1}s)"))
                        .unwrap_or_default();

                    println!(
                        "[{icon}] {name} {status}{duration}{error}",
                        name = step.name,
                        status = step.status,
                        duration = duration_suffix,
                        error = error_suffix,
                    );
                }
                last_step_count = state.steps.len();

                if let Some(ref current) = state.current_step {
                    println!("--- status: {} | step: {current}", state.status);
                }

                match state.status {
                    AgentStatus::Done => {
                        info!("Agent completed successfully");
                        return Ok(());
                    }
                    AgentStatus::Failed => {
                        let err_msg = state
                            .steps
                            .iter()
                            .rev()
                            .find(|s| s.status == StepStatus::Failed)
                            .and_then(|s| s.error.as_deref())
                            .unwrap_or("unknown error");
                        error!("Agent failed: {err_msg}");
                        anyhow::bail!(
                            "Agent failed at step: {}",
                            state.current_step.unwrap_or_default()
                        );
                    }
                    AgentStatus::WaitingForInput => {
                        info!(
                            waiting_for = ?state.waiting_for,
                            "Agent is waiting for input"
                        );
                    }
                    _ => {}
                }
            }
            Ok(None) => {
                if !running {
                    error!("Container exited before writing state.json");
                    anyhow::bail!("Agent container exited without producing state");
                }
                info!("Waiting for agent to write state.json...");
            }
            Err(e) => {
                warn!("Failed to read state: {e}");
            }
        }

        if !running {
            anyhow::bail!("Agent container exited unexpectedly");
        }
    }
}
