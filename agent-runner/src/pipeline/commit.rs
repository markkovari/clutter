use std::path::Path;

use tracing::warn;

use crate::cmd;
use crate::nats_client::NatsPublisher;
use crate::state::{AgentState, StepStatus};

use super::{Config, log_step};

pub(crate) async fn step_git_commit_push(
    config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
    iteration: u32,
) {
    log_step(state, nats, "git.commit", "running", state_file).await;
    nats.publish_event("git.commit", "started", None).await;
    state.log("Committing changes...");

    let _ = cmd::run("git", &["add", "-A"], Some(repo_dir)).await;

    let nothing_to_commit = cmd::run("git", &["diff", "--cached", "--quiet"], Some(repo_dir))
        .await
        .map(|o| o.success)
        .unwrap_or(false);

    if nothing_to_commit {
        state.add_step("git.commit", StepStatus::Skipped, None, None);
        state.log("Nothing to commit");
    } else {
        let commit_msg = format!(
            "agent/{}: {}\n\nTask-ID: {}\nIterations: {iteration}\nCo-authored-by: Clutter Agent <agent@clutter.local>",
            config.agent_id,
            &config.task_description.chars().take(72).collect::<String>(),
            config.task_id,
        );

        let commit_out = cmd::run("git", &["commit", "-m", &commit_msg], Some(repo_dir)).await;
        match commit_out {
            Ok(o) if o.success => state.add_step("git.commit", StepStatus::Success, None, None),
            Ok(o) => {
                state.add_step(
                    "git.commit",
                    StepStatus::Failed,
                    Some(o.stderr.clone()),
                    None,
                );
                warn!("Git commit failed: {}", o.stderr);
            }
            Err(e) => warn!("Git commit error: {e}"),
        }

        let push_out = cmd::run(
            "git",
            &["push", "origin", &config.git_branch, "--force-with-lease"],
            Some(repo_dir),
        )
        .await;

        match push_out {
            Ok(o) if o.success => {
                state.log(&format!("Pushed branch {}", config.git_branch));
                state.add_step("git.push", StepStatus::Success, None, None);
            }
            Ok(o) => {
                state.log(&format!("WARNING: push failed -- {}", o.stderr));
                state.add_step("git.push", StepStatus::Failed, Some(o.stderr), None);
            }
            Err(e) => state.log(&format!("WARNING: push error -- {e}")),
        }
    }
    nats.publish_event("git.commit", "success", None).await;
}
