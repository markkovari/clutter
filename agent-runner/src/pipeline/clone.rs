use anyhow::{Result, bail};
use std::path::Path;
use std::time::Instant;

use crate::cmd;
use crate::nats_client::NatsPublisher;
use crate::state::{AgentState, StepStatus};

use super::{Config, log_step};

pub(crate) async fn step_clone(
    config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
) -> Result<()> {
    log_step(state, nats, "clone", "cloning", state_file).await;
    nats.publish_event("clone", "started", None).await;
    let t0 = Instant::now();

    let out = cmd::run(
        "git",
        &[
            "clone",
            "--depth",
            "50",
            &config.repo_url,
            &repo_dir.to_string_lossy(),
        ],
        None,
    )
    .await?;

    if !out.success {
        state.add_step("clone", StepStatus::Failed, Some(out.stderr.clone()), None);
        nats.publish_event("clone", "failed", Some(&out.stderr))
            .await;
        bail!("{}", out.stderr);
    }

    state.add_step(
        "clone",
        StepStatus::Success,
        None,
        Some(t0.elapsed().as_secs_f64()),
    );
    nats.publish_event("clone", "success", None).await;
    state.log(&format!("Cloned {} OK", config.repo_url));

    // Checkout branch
    let _ = cmd::run(
        "git",
        &["checkout", "-b", &config.git_branch],
        Some(repo_dir),
    )
    .await;

    Ok(())
}
