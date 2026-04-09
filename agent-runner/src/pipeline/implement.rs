use anyhow::{Result, bail};
use std::path::Path;
use std::time::Instant;

use crate::nats_client::NatsPublisher;
use crate::state::{AgentState, StepStatus};

use super::{Config, log_step, run_claude};

#[allow(clippy::too_many_arguments)]
pub(crate) async fn step_claude_implement(
    config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
    knowledge_context: &str,
    has_kubectl: bool,
    has_helm: bool,
) -> Result<String> {
    log_step(state, nats, "claude.implement", "running", state_file).await;
    nats.publish_event("claude.implement", "started", None)
        .await;
    let t0 = Instant::now();

    let k8s_str = if has_kubectl { "yes" } else { "no" };
    let helm_str = if has_helm { "yes" } else { "no" };

    let prompt = format!(
        "You are an autonomous software agent.\n\n\
         Your task:\n<task>\n{}\n</task>\n\n\
         Relevant knowledge from previous tasks:\n<knowledge>\n{}\n</knowledge>\n\n\
         Repository cloned to: {}\n\
         Working branch: {}\n\
         K8s available: {}\n\
         Helm available: {}\n\n\
         Instructions:\n\
         1. Read the existing code and understand what already exists\n\
         2. Implement the task -- make real, committed changes\n\
         3. Write tests appropriate for this codebase\n\
         4. If K8s/Helm are available, write tests that will pass as a helm test pod\n\
         5. Do NOT commit -- just make the changes on disk\n\n\
         Reply with a brief summary of what you changed.",
        config.task_description,
        knowledge_context,
        repo_dir.display(),
        config.git_branch,
        k8s_str,
        helm_str,
    );

    let response = run_claude(repo_dir, &prompt, nats).await?;

    // Detect auth failures
    if response.trim().is_empty() {
        state.add_step(
            "claude.implement",
            StepStatus::Failed,
            Some("Empty output".into()),
            None,
        );
        nats.publish_event("claude.implement", "failed", Some("Empty output"))
            .await;
        bail!("Claude returned empty output — check authentication");
    }

    state.add_step(
        "claude.implement",
        StepStatus::Success,
        None,
        Some(t0.elapsed().as_secs_f64()),
    );
    nats.publish_event("claude.implement", "success", None)
        .await;

    let summary: String = response.lines().take(3).collect::<Vec<_>>().join(" ");
    state.log(&format!("Implementation: {summary}"));
    Ok(summary)
}
