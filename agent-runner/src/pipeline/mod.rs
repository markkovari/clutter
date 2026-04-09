mod build_recipe;
mod ci;
mod clone;
mod commit;
mod docker_build;
mod helm;
mod implement;
mod k8s;
mod knowledge;
mod pr;
mod report;
mod verify;

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

use crate::cmd::{self, cluster_reachable, which};
use crate::nats_client::NatsPublisher;
use crate::state::{AgentState, AgentStatus, StepStatus};

const WORKSPACE: &str = "/workspace";

pub struct Config {
    pub agent_id: String,
    pub task_id: String,
    pub task_description: String,
    pub repo_url: String,
    pub git_branch: String,
    pub nats_url: String,
    pub control_plane_url: String,
    pub max_retries: u32,
    pub helm_chart: String,
    pub helm_values: String,
    pub k8s_namespace: String,
    pub image_registry: String,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let agent_id = std::env::var("AGENT_ID").unwrap_or_else(|_| "agent-1".into());
        let task_id = std::env::var("TASK_ID")
            .unwrap_or_else(|_| format!("task-{}", chrono::Utc::now().timestamp()));
        let task_description =
            std::env::var("TASK_DESCRIPTION").context("TASK_DESCRIPTION is required")?;
        let repo_url = std::env::var("REPO_URL").context("REPO_URL is required")?;

        let slug: String = task_description
            .to_lowercase()
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .take(40)
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        let git_branch =
            std::env::var("GIT_BRANCH").unwrap_or_else(|_| format!("{agent_id}/{slug}"));

        Ok(Self {
            k8s_namespace: std::env::var("K8S_NAMESPACE")
                .unwrap_or_else(|_| format!("clutter-agent-{agent_id}")),
            agent_id,
            task_id,
            task_description,
            repo_url,
            git_branch,
            nats_url: std::env::var("NATS_URL").unwrap_or_default(),
            control_plane_url: std::env::var("CONTROL_PLANE_URL").unwrap_or_default(),
            max_retries: std::env::var("MAX_RETRIES")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(5),
            helm_chart: std::env::var("HELM_CHART")
                .unwrap_or_else(|_| "/charts/clutter-app".into()),
            helm_values: std::env::var("HELM_VALUES").unwrap_or_default(),
            image_registry: std::env::var("IMAGE_REGISTRY")
                .unwrap_or_else(|_| "registry.internal".into()),
        })
    }
}

// ── Main entry ───────────────────────────────────────────────────────────────

pub async fn run(config: Config) -> Result<()> {
    let state_file = PathBuf::from(WORKSPACE).join("state.json");
    let repo_dir = PathBuf::from(WORKSPACE).join("repo");

    std::fs::create_dir_all(WORKSPACE)?;
    let mut state = AgentState::new();
    state.write(&state_file)?;

    let mut nats = if config.nats_url.is_empty() {
        NatsPublisher::disabled(&config.agent_id, &config.task_id)
    } else {
        NatsPublisher::connect(&config.nats_url, &config.agent_id, &config.task_id).await
    };

    // Heartbeat task
    let heartbeat_handle = if !config.control_plane_url.is_empty() {
        let url = format!(
            "{}/api/tasks/{}/heartbeat",
            config.control_plane_url, config.task_id
        );
        Some(tokio::spawn(async move {
            let client = reqwest::Client::new();
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(120)).await;
                let _ = client.post(&url).send().await;
            }
        }))
    } else {
        None
    };

    let result = run_pipeline(&config, &mut state, &state_file, &repo_dir, &mut nats).await;

    if let Some(h) = heartbeat_handle {
        h.abort();
    }

    nats.flush_logs().await;
    match &result {
        Ok(()) => {
            state.finish(AgentStatus::Done);
            nats.publish_event("pipeline", "success", None).await;
        }
        Err(e) => {
            state.finish(AgentStatus::Failed);
            nats.publish_event("pipeline", "failed", Some(&e.to_string()))
                .await;
        }
    }
    state.write(&state_file)?;

    result
}

// ── Pipeline steps ───────────────────────────────────────────────────────────

async fn run_pipeline(
    config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
) -> Result<()> {
    // ── 1. Clone ─────────────────────────────────────────────────────────
    clone::step_clone(config, state, state_file, repo_dir, nats).await?;

    // ── 2. K8s namespace provisioning (optional) ─────────────────────────
    // Check if K8s cluster is actually reachable (not just binary exists)
    let has_kubectl = which("kubectl") && cluster_reachable().await;
    let has_helm = which("helm") && has_kubectl;
    if has_kubectl {
        k8s::step_k8s_provision(config, state, state_file, nats).await;
    } else {
        state.log("kubectl not available — skipping K8s provisioning");
        state.add_step("k8s.provision", StepStatus::Skipped, None, None);
    }

    // ── 3. Query knowledge ───────────────────────────────────────────────
    let knowledge_context = knowledge::step_knowledge_query(config, state).await;

    // ── 3b. Get or discover build recipe ─────────────────────────────────
    let build_recipe = build_recipe::step_get_build_recipe(config, state, repo_dir, nats).await;

    // ── 4. Claude implements the task ────────────────────────────────────
    let summary = implement::step_claude_implement(
        config,
        state,
        state_file,
        repo_dir,
        nats,
        &knowledge_context,
        has_kubectl,
        has_helm,
    )
    .await?;

    // ── 5. Docker image build (optional) ─────────────────────────────────
    let (mut image_repo, mut image_tag) = if repo_dir.join("Dockerfile").exists() && which("docker")
    {
        docker_build::step_docker_build(config, state, state_file, repo_dir, nats).await?
    } else {
        state.add_step("docker.build", StepStatus::Skipped, None, None);
        state.log("No Dockerfile or Docker unavailable — skipping image build");
        ("node:22-alpine".to_string(), "latest".to_string())
    };

    // ── 6. Helm deploy + test loop (optional) ────────────────────────────
    let mut iteration = 0u32;
    if has_helm && has_kubectl {
        iteration = helm::step_helm_loop(
            config,
            state,
            state_file,
            repo_dir,
            nats,
            &mut image_repo,
            &mut image_tag,
        )
        .await?;
    } else {
        state.log("Helm/K8s not available — skipping deploy+test loop");
        state.add_step("helm.test", StepStatus::Skipped, None, None);
    }

    // ── 7. Local verification using build recipe ──────────────────────────
    if !build_recipe.is_empty() {
        verify::step_verify_with_recipe(state, state_file, repo_dir, nats, &build_recipe).await;
    }

    // ── 8. Commit + push + PR (skip for report-only tasks) ────────────
    let report_only = config
        .task_description
        .to_lowercase()
        .contains("[report-only]");
    let pr_url = if report_only {
        state.log("Report-only task — skipping commit/push/PR");
        state.add_step("git.commit", StepStatus::Skipped, None, None);
        state.add_step("gh.pr", StepStatus::Skipped, None, None);
        String::new()
    } else {
        commit::step_git_commit_push(config, state, state_file, repo_dir, nats, iteration).await;
        let url =
            pr::step_create_pr(config, state, state_file, repo_dir, nats, iteration).await;

        // ── 9. Wait for CI + fix if red ────────────────────────────────
        if !url.is_empty() && which("gh") {
            ci::step_ci_fix_loop(config, state, state_file, repo_dir, nats, &url).await;
        }
        url
    };

    // ── 10. Report to control plane ──────────────────────────────────────
    report::step_report(config, &summary, &pr_url).await;

    // ── 11. K8s teardown ─────────────────────────────────────────────────
    if has_kubectl {
        let _ = cmd::run(
            "kubectl",
            &["delete", "namespace", &config.k8s_namespace, "--wait=false"],
            None,
        )
        .await;
        state.add_step("k8s.teardown", StepStatus::Success, None, None);
        state.log("Namespace teardown initiated");
    }

    state.log(&format!(
        "Done. PR: {} Iterations: {iteration}",
        if pr_url.is_empty() { "none" } else { &pr_url },
    ));
    nats.publish_conversation(
        "system",
        &format!("Task complete. PR: {pr_url}. Iterations: {iteration}."),
    )
    .await;

    Ok(())
}

// ── Shared helpers ───────────────────────────────────────────────────────────

/// Run Claude CLI and return the response text.
pub(crate) async fn run_claude(
    cwd: &Path,
    prompt: &str,
    nats: &mut NatsPublisher,
) -> Result<String> {
    nats.publish_conversation("user", prompt).await;

    let output = tokio::process::Command::new("claude")
        .args([
            "--print",
            "--dangerously-skip-permissions",
            "--allowedTools",
            "Bash,Read,Write,Edit,Glob,Grep",
            "--max-turns",
            "30",
            prompt,
        ])
        .current_dir(cwd)
        .output()
        .await
        .context("Failed to run claude")?;

    let response = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    // Detect auth failures
    if stderr.contains("Not logged in") || stderr.contains("configuration file not found") {
        anyhow::bail!("Claude auth failed — ensure credentials are available: {stderr}");
    }

    if !output.status.success() || response.trim().is_empty() {
        let err = if response.trim().is_empty() && stderr.is_empty() {
            "Claude returned empty output".to_string()
        } else {
            format!("Claude failed: {stderr}")
        };
        anyhow::bail!("{err}");
    }

    nats.publish_conversation("assistant", &response).await;
    Ok(response)
}

pub(crate) async fn log_step(
    state: &mut AgentState,
    nats: &mut NatsPublisher,
    step: &str,
    status: &str,
    state_file: &Path,
) {
    state.status = match status {
        "cloning" => AgentStatus::Cloning,
        _ => AgentStatus::Running,
    };
    state.current_step = Some(step.to_string());
    let msg = format!("Step: {step}");
    state.log(&msg);
    nats.buffer_log(&msg).await;
    let _ = state.write(state_file);
}

pub(crate) fn urlencoded(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' | '.' | '~' => c.to_string(),
            ' ' => "+".to_string(),
            _ => format!("%{:02X}", c as u32),
        })
        .collect()
}
