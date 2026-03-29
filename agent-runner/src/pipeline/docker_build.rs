use anyhow::{Result, bail};
use std::path::Path;
use std::time::Instant;

use crate::cmd;
use crate::nats_client::NatsPublisher;
use crate::state::{AgentState, StepStatus};

use super::{Config, log_step};

pub(crate) async fn step_docker_build(
    config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
) -> Result<(String, String)> {
    log_step(state, nats, "docker.build", "running", state_file).await;
    nats.publish_event("docker.build", "started", None).await;
    let t0 = Instant::now();
    state.log("Building Docker image...");

    let sha = cmd::run("git", &["rev-parse", "--short", "HEAD"], Some(repo_dir))
        .await
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_else(|_| chrono::Utc::now().timestamp().to_string());

    let full_tag = format!(
        "{}/{}/app:{}-{}",
        config.image_registry, config.k8s_namespace, config.agent_id, sha
    );

    let out = cmd::run(
        "docker",
        &["build", "-t", &full_tag, &repo_dir.to_string_lossy()],
        None,
    )
    .await?;

    if !out.success {
        state.add_step(
            "docker.build",
            StepStatus::Failed,
            Some(out.stderr.clone()),
            None,
        );
        nats.publish_event("docker.build", "failed", Some(&out.stderr))
            .await;
        bail!("Docker build failed: {}", out.stderr);
    }

    // Best-effort push
    let _ = cmd::run("docker", &["push", &full_tag], None).await;

    state.add_step(
        "docker.build",
        StepStatus::Success,
        None,
        Some(t0.elapsed().as_secs_f64()),
    );
    nats.publish_event("docker.build", "success", None).await;
    state.log(&format!("Image built: {full_tag}"));

    let (repo, tag) = full_tag
        .rsplit_once(':')
        .map(|(r, t)| (r.to_string(), t.to_string()))
        .unwrap_or((full_tag.clone(), "latest".into()));
    Ok((repo, tag))
}
