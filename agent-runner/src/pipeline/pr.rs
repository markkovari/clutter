use std::path::Path;

use tracing::warn;

use crate::cmd::{self, which};
use crate::nats_client::NatsPublisher;
use crate::state::{AgentState, StepStatus};

use super::{Config, log_step};

pub(crate) async fn step_create_pr(
    config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
    iteration: u32,
) -> String {
    log_step(state, nats, "gh.pr", "running", state_file).await;
    nats.publish_event("gh.pr", "started", None).await;
    state.log("Creating PR...");

    let mut pr_url = String::new();

    if which("gh") {
        let pr_body = format!(
            "## Summary\n\n{}\n\n**Agent:** {}\n**Task ID:** {}\n**Iterations:** {}\n\n*Created automatically by Clutter*",
            config.task_description, config.agent_id, config.task_id, iteration,
        );
        let pr_title = format!(
            "agent/{}: {}",
            config.agent_id,
            &config.task_description.chars().take(72).collect::<String>(),
        );

        match cmd::run(
            "gh",
            &[
                "pr",
                "create",
                "--head",
                &config.git_branch,
                "--base",
                "main",
                "--title",
                &pr_title,
                "--body",
                &pr_body,
            ],
            Some(repo_dir),
        )
        .await
        {
            Ok(out) => {
                if let Some(url) = out.stdout.lines().find(|l| l.starts_with("https://")) {
                    pr_url = url.to_string();
                    state.log(&format!("PR: {pr_url}"));
                } else {
                    let reason = out
                        .stderr
                        .lines()
                        .next()
                        .or_else(|| out.stdout.lines().next())
                        .unwrap_or("gh returned empty output");
                    state.log(&format!("PR creation failed: {reason}"));
                    warn!(
                        "gh pr create: stdout={}, stderr={}",
                        out.stdout.trim(),
                        out.stderr.trim()
                    );
                }
            }
            Err(e) => state.log(&format!("PR creation error: {e}")),
        }
    }

    let pr_step_status = if pr_url.is_empty() {
        StepStatus::Skipped
    } else {
        StepStatus::Success
    };
    let pr_event_status = if pr_url.is_empty() {
        "skipped"
    } else {
        "success"
    };
    state.add_step("gh.pr", pr_step_status, None, None);
    nats.publish_event("gh.pr", pr_event_status, None).await;
    pr_url
}
