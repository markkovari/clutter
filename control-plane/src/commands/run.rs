use anyhow::Result;
use std::time::Duration;
use tracing::{error, info, warn};

#[cfg(feature = "docker")]
use clutter_control_plane::{
    docker::AgentContainer,
    state::{AgentStatus, StepStatus},
    store::EventStore,
};

#[cfg(feature = "docker")]
#[allow(clippy::too_many_arguments)]
pub async fn execute(
    image: String,
    repo: String,
    name: String,
    poll_interval: u64,
    volume: Vec<String>,
    nats_url: Option<String>,
    surreal_url: String,
    surreal_user: String,
    surreal_pass: String,
) -> Result<()> {
    if let Some(ref nats_url) = nats_url {
        let store = EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await?;
        let nats_url = nats_url.clone();
        tokio::spawn(async move {
            if let Err(e) = clutter_control_plane::nats::subscribe_and_store(&nats_url, store).await
            {
                error!("NATS subscriber error: {e}");
            }
        });
    }

    let mut env_extra = Vec::new();
    if let Some(ref nats_url) = nats_url {
        env_extra.push(format!("NATS_URL={nats_url}"));
    }

    info!(image = %image, repo = %repo, "Starting agent");
    let container = AgentContainer::start(&image, &repo, &name, &volume, &env_extra).await?;
    let result = poll_loop(&container, Duration::from_secs(poll_interval)).await;
    if let Err(e) = container.cleanup().await {
        warn!("Cleanup failed: {e}");
    }
    result
}

#[cfg(not(feature = "docker"))]
pub async fn execute(
    _image: String,
    _repo: String,
    _name: String,
    _poll_interval: u64,
    _volume: Vec<String>,
    _nats_url: Option<String>,
    _surreal_url: String,
    _surreal_user: String,
    _surreal_pass: String,
) -> Result<()> {
    anyhow::bail!("Docker support not compiled — rebuild with `--features docker`");
}

#[cfg(feature = "docker")]
async fn poll_loop(container: &AgentContainer, interval: Duration) -> Result<()> {
    let mut last_step_count = 0;

    loop {
        tokio::time::sleep(interval).await;

        let running = container.is_running().await.unwrap_or(false);

        match container.read_state().await {
            Ok(Some(state)) => {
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
                        info!(waiting_for = ?state.waiting_for, "Agent is waiting for input");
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
