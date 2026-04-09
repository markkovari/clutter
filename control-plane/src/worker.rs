//! Shared agent worker logic — used by both the fixed pool (main.rs) and
//! the auto-scaler (scaler.rs).

use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use tokio::sync::Mutex;
use tracing::{error, info, warn};

use crate::broadcast::{Broadcaster, WsEvent};
use crate::conflicts::ConflictTracker;
#[cfg(feature = "docker")]
use crate::docker::AgentContainer;
use crate::store::{EventStore, KnowledgeInput};
use crate::tasks::Task;

/// Configuration for running an agent task. Replaces 14+ raw parameters.
#[derive(Clone)]
pub struct AgentWorkerConfig {
    pub image: String,
    pub default_repo: String,
    pub volumes: Vec<String>,
    pub nats_url: String,
    pub backend: String,
    pub control_plane_url: String,
}

/// Create a URL-safe branch slug from a description.
pub fn branch_slug(description: &str) -> String {
    description
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .take(40)
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

/// Execute a single task in a container. Handles:
/// - Environment setup (NATS, control-plane URLs rewritten for Docker)
/// - Docker/K8s backend selection
/// - Container lifecycle (start, wait, cleanup)
/// - Result handling (success → complete, failure → requeue/fail)
/// - Knowledge storage
/// - WebSocket status broadcasting
///
/// Returns Ok(()) on success, Err on failure.
pub async fn run_task(
    agent_id: &str,
    task: &Task,
    config: &AgentWorkerConfig,
    store: &Arc<EventStore>,
    tracker: &Arc<Mutex<ConflictTracker>>,
    broadcaster: &Broadcaster,
) -> Result<()> {
    let task_id = task.id.clone().unwrap_or_default();
    let effective_repo = task
        .repo_url
        .as_deref()
        .filter(|u| !u.is_empty())
        .unwrap_or(&config.default_repo);

    if effective_repo.is_empty() {
        warn!(agent = %agent_id, task = %task_id, "No repo URL — skipping");
        let _ = store.fail_task(&task_id, "No repo URL configured").await;
        anyhow::bail!("No repo URL");
    }

    let slug = branch_slug(&task.description);
    let branch = format!("{agent_id}/{slug}");
    let container_name = format!("clutter-{}-{}", agent_id, &task_id[..task_id.len().min(8)]);

    let task_start = Instant::now();

    info!(agent = %agent_id, task = %task_id, desc = %task.description, "Running task");

    // Broadcast agent status
    let _ = broadcaster.send(WsEvent::AgentStatus {
        agent_id: agent_id.to_string(),
        status: "running".to_string(),
        iteration: 0,
        current_step: Some(task.description.chars().take(60).collect()),
    });

    // Build environment — rewrite localhost for Docker networking
    let docker_nats = config
        .nats_url
        .replace("localhost", "host.docker.internal")
        .replace("127.0.0.1", "host.docker.internal");
    let docker_cp_url = config
        .control_plane_url
        .replace("localhost", "host.docker.internal")
        .replace("127.0.0.1", "host.docker.internal");

    let mut env_extra = vec![
        format!("AGENT_ID={agent_id}"),
        format!("TASK_ID={task_id}"),
        format!("TASK_DESCRIPTION={}", task.description),
        format!("REPO_URL={effective_repo}"),
        format!("NATS_URL={docker_nats}"),
        format!("GIT_BRANCH={branch}"),
    ];
    if task.max_turns > 0 {
        env_extra.push(format!("MAX_TURNS={}", task.max_turns));
    }
    if !config.control_plane_url.is_empty() {
        env_extra.push(format!("CONTROL_PLANE_URL={docker_cp_url}"));
    }
    if let Ok(key) = std::env::var("ANTHROPIC_API_KEY")
        && !key.is_empty()
    {
        env_extra.push(format!("ANTHROPIC_API_KEY={key}"));
    }
    if let Ok(output) = std::process::Command::new("gh")
        .args(["auth", "token"])
        .output()
    {
        let token = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !token.is_empty() && output.status.success() {
            env_extra.push(format!("GH_TOKEN={token}"));
        }
    }

    // Register agent as active
    tracker.lock().await.update(agent_id, vec![]);

    // Run the container
    let poll_result = run_backend(
        agent_id,
        &task_id,
        config,
        effective_repo,
        &container_name,
        &env_extra,
        store,
        tracker,
    )
    .await;

    tracker.lock().await.remove(agent_id);

    // Broadcast idle status
    let _ = broadcaster.send(WsEvent::AgentStatus {
        agent_id: agent_id.to_string(),
        status: "idle".to_string(),
        iteration: 0,
        current_step: None,
    });

    let duration = task_start.elapsed().as_secs() as u32;

    match poll_result {
        Ok(()) => {
            info!(agent = %agent_id, task = %task_id, duration_secs = duration, "Task completed");
            let _ = store.set_task_duration(&task_id, duration).await;

            let content = format!(
                "Task '{}' completed by {}. Branch: {}",
                task.description, agent_id, branch
            );
            let mut ki = KnowledgeInput::new(&content, &task_id)
                .tags(&["task", "success"])
                .agent(agent_id)
                .role("system")
                .task(&task_id)
                .kind("task_summary");
            if let Some(ref pid) = task.project_id {
                ki = ki.project(pid);
            }
            let _ = store.store_knowledge(&ki).await;

            let _ = store
                .complete_task(&task_id, Some("Pipeline completed"), Some(&branch), None)
                .await;
            let _ = broadcaster.send(WsEvent::TaskUpdate {
                task_id: task_id.clone(),
                status: "done".to_string(),
                pr_url: None,
                branch_name: Some(branch),
            });
            Ok(())
        }
        Err(e) => {
            warn!(agent = %agent_id, task = %task_id, "Task failed: {e}");

            let content = format!("Task '{}' FAILED on {}: {e}", task.description, agent_id);
            let mut ki = KnowledgeInput::new(&content, &task_id)
                .tags(&["task", "failure"])
                .agent(agent_id)
                .role("system")
                .task(&task_id)
                .kind("task_summary");
            if let Some(ref pid) = task.project_id {
                ki = ki.project(pid);
            }
            let _ = store.store_knowledge(&ki).await;

            if task.attempts < task.max_attempts {
                let _ = store.requeue_task(&task_id).await;
                let _ = broadcaster.send(WsEvent::TaskUpdate {
                    task_id: task_id.clone(),
                    status: "open".to_string(),
                    pr_url: None,
                    branch_name: Some(branch),
                });
            } else {
                let _ = store.fail_task(&task_id, &e.to_string()).await;
                let _ = broadcaster.send(WsEvent::TaskUpdate {
                    task_id: task_id.clone(),
                    status: "failed".to_string(),
                    pr_url: None,
                    branch_name: Some(branch),
                });
            }
            Err(e)
        }
    }
}

/// Run the appropriate backend (K8s or Docker) based on config.
/// Feature-gated so only compiled backends are available.
#[allow(clippy::too_many_arguments)]
async fn run_backend(
    agent_id: &str,
    task_id: &str,
    config: &AgentWorkerConfig,
    effective_repo: &str,
    container_name: &str,
    env_extra: &[String],
    store: &Arc<EventStore>,
    tracker: &Arc<Mutex<ConflictTracker>>,
) -> Result<()> {
    #[cfg(feature = "k8s")]
    if config.backend == "k8s" {
        use crate::k8s::AgentJob;
        let job_name = container_name.replace('_', "-").to_lowercase();
        let job_name = if job_name.len() > 63 {
            job_name[..63].to_string()
        } else {
            job_name
        };
        return match AgentJob::start(&config.image, effective_repo, &job_name, env_extra).await {
            Ok(job) => {
                let result = match job.wait_for_exit().await {
                    Ok(0) => Ok(()),
                    Ok(code) => Err(anyhow::anyhow!("K8s Job exited with code {code}")),
                    Err(e) => Err(e),
                };
                let _ = job.cleanup().await;
                result
            }
            Err(e) => {
                error!(agent = %agent_id, task = %task_id, "Failed to create K8s Job: {e}");
                let _ = store.fail_task(task_id, &e.to_string()).await;
                tracker.lock().await.remove(agent_id);
                Err(e)
            }
        };
    }

    #[cfg(not(feature = "k8s"))]
    if config.backend == "k8s" {
        let _ = (
            agent_id,
            task_id,
            effective_repo,
            container_name,
            env_extra,
            store,
            tracker,
        );
        anyhow::bail!("K8s support not compiled — rebuild with `--features k8s`");
    }

    #[cfg(feature = "docker")]
    {
        return match AgentContainer::start(
            &config.image,
            effective_repo,
            container_name,
            &config.volumes,
            env_extra,
        )
        .await
        {
            Ok(container) => {
                let code = container.wait_for_exit().await.unwrap_or(1);
                let result = if code == 0 {
                    Ok(())
                } else {
                    Err(anyhow::anyhow!("Container exited with code {code}"))
                };
                let _ = container.cleanup().await;
                result
            }
            Err(e) => {
                error!(agent = %agent_id, task = %task_id, "Failed to start container: {e}");
                let _ = store.fail_task(task_id, &e.to_string()).await;
                tracker.lock().await.remove(agent_id);
                Err(e)
            }
        };
    }

    #[cfg(not(feature = "docker"))]
    {
        let _ = (
            agent_id,
            task_id,
            effective_repo,
            container_name,
            env_extra,
            store,
            tracker,
        );
        anyhow::bail!("Docker support not compiled — rebuild with `--features docker`");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_branch_slug_simple() {
        assert_eq!(branch_slug("fix login bug"), "fix-login-bug");
    }

    #[test]
    fn test_branch_slug_special_chars() {
        // trailing dashes are trimmed by trim_matches('-')
        assert_eq!(
            branch_slug("fix: the bug (urgent!)"),
            "fix--the-bug--urgent"
        );
    }

    #[test]
    fn test_branch_slug_truncation() {
        let input = "a]".repeat(30); // 60 chars
        let result = branch_slug(&input);
        assert!(
            result.len() <= 40,
            "slug length {} exceeds 40",
            result.len()
        );
    }

    #[test]
    fn test_branch_slug_trim_dashes() {
        assert_eq!(branch_slug("!!hello world!!"), "hello-world");
    }

    #[test]
    fn test_branch_slug_empty() {
        assert_eq!(branch_slug(""), "");
    }

    #[test]
    fn test_branch_slug_unicode() {
        // Rust's is_alphanumeric() treats CJK as alphanumeric, so they
        // are kept (lowercased is a no-op for CJK). The space becomes a dash.
        let result = branch_slug("修复 bug");
        assert_eq!(result, "修复-bug");
    }

    #[test]
    fn test_branch_slug_all_special() {
        assert_eq!(branch_slug("!@#$%^"), "");
    }

    #[test]
    fn test_branch_slug_uppercase() {
        assert_eq!(branch_slug("Fix THE Bug"), "fix-the-bug");
    }
}
