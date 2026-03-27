use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::time::Instant;
use tokio::process::Command;
use tracing::warn;

use crate::nats_client::NatsPublisher;
use crate::state::AgentState;

const WORKSPACE: &str = "/workspace";

pub struct Config {
    pub agent_id: String,
    pub task_id: String,
    pub task_description: String,
    pub repo_url: String,
    pub git_branch: String,
    pub nats_url: String,
    pub control_plane_url: String,
    #[expect(dead_code)]
    pub max_retries: u32,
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
        })
    }
}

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

    // Cleanup heartbeat
    if let Some(h) = heartbeat_handle {
        h.abort();
    }

    // Final state
    nats.flush_logs().await;
    match &result {
        Ok(()) => {
            state.finish("done");
            nats.publish_event("pipeline", "success", None).await;
        }
        Err(e) => {
            state.finish("failed");
            nats.publish_event("pipeline", "failed", Some(&e.to_string()))
                .await;
        }
    }
    state.write(&state_file)?;

    result
}

async fn run_pipeline(
    config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
) -> Result<()> {
    // ── 1. Clone ─────────────────────────────────────────────────────────
    log_step(state, nats, "clone", "cloning", state_file).await;
    nats.publish_event("clone", "started", None).await;
    let t0 = Instant::now();

    let clone_output = Command::new("git")
        .args([
            "clone",
            "--depth",
            "50",
            &config.repo_url,
            &repo_dir.to_string_lossy(),
        ])
        .output()
        .await
        .context("Failed to run git clone")?;

    if !clone_output.status.success() {
        let stderr = String::from_utf8_lossy(&clone_output.stderr);
        state.add_step("clone", "failed", Some(stderr.to_string()), None);
        nats.publish_event("clone", "failed", Some(&stderr)).await;
        bail!("Git clone failed: {stderr}");
    }

    state.add_step("clone", "success", None, Some(t0.elapsed().as_secs()));
    nats.publish_event("clone", "success", None).await;
    state.log(&format!("Cloned {} OK", config.repo_url));

    // Checkout branch
    let _ = Command::new("git")
        .args(["checkout", "-b", &config.git_branch])
        .current_dir(repo_dir)
        .output()
        .await;

    // ── 2. Query knowledge ───────────────────────────────────────────────
    let knowledge_context = if !config.control_plane_url.is_empty() {
        let url = format!(
            "{}/api/knowledge/search?q={}&limit=5",
            config.control_plane_url,
            urlencoded(&config.task_description)
        );
        reqwest::get(&url)
            .await
            .ok()
            .and_then(|r| {
                if r.status().is_success() {
                    Some(r)
                } else {
                    None
                }
            })
            .map(|r| tokio::runtime::Handle::current().block_on(r.text()))
            .and_then(|t| t.ok())
            .unwrap_or_else(|| "[]".to_string())
    } else {
        "[]".to_string()
    };
    state.add_step("knowledge.query", "success", None, None);
    state.log("Knowledge context fetched");

    // ── 3. Claude implements the task ────────────────────────────────────
    log_step(state, nats, "claude.implement", "running", state_file).await;
    nats.publish_event("claude.implement", "started", None)
        .await;
    let t0 = Instant::now();

    let prompt = format!(
        "You are an autonomous software agent.\n\n\
         Your task:\n<task>\n{}\n</task>\n\n\
         Relevant knowledge from previous tasks:\n<knowledge>\n{}\n</knowledge>\n\n\
         Repository cloned to: {}\n\
         Working branch: {}\n\n\
         Instructions:\n\
         1. Read the existing code and understand what already exists\n\
         2. Implement the task -- make real, committed changes\n\
         3. Write tests appropriate for this codebase\n\
         4. Do NOT commit -- just make the changes on disk\n\n\
         Reply with a brief summary of what you changed.",
        config.task_description,
        knowledge_context,
        repo_dir.display(),
        config.git_branch,
    );

    nats.publish_conversation("user", &prompt).await;

    // Agent container runs as non-root user so --dangerously-skip-permissions works.
    let claude_args = vec![
        "--print".to_string(),
        "--bare".to_string(),
        "--dangerously-skip-permissions".to_string(),
        "--allowedTools".to_string(),
        "Bash,Read,Write,Edit,Glob,Grep".to_string(),
        "--max-turns".to_string(),
        "30".to_string(),
        prompt,
    ];

    let claude_output = Command::new("claude")
        .args(&claude_args)
        .current_dir(repo_dir)
        .output()
        .await
        .context("Failed to run claude")?;

    let response = String::from_utf8_lossy(&claude_output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&claude_output.stderr).to_string();

    // Detect auth failures — Claude exits 0 but prints "Not logged in" to stderr
    if stderr.contains("Not logged in") || stderr.contains("configuration file not found") {
        state.add_step("claude.implement", "failed", Some(stderr.clone()), None);
        nats.publish_event("claude.implement", "failed", Some(&stderr))
            .await;
        bail!("Claude auth failed — ensure .claude.json is mounted: {stderr}");
    }

    if !claude_output.status.success() || response.trim().is_empty() {
        let err = if response.trim().is_empty() && stderr.is_empty() {
            "Claude returned empty output".to_string()
        } else if !claude_output.status.success() {
            format!("Claude exited with error: {stderr}")
        } else {
            stderr.clone()
        };
        state.add_step("claude.implement", "failed", Some(err.clone()), None);
        nats.publish_event("claude.implement", "failed", Some(&err))
            .await;
        bail!("Claude failed: {err}");
    }

    nats.publish_conversation("assistant", &response).await;
    state.add_step(
        "claude.implement",
        "success",
        None,
        Some(t0.elapsed().as_secs()),
    );
    nats.publish_event("claude.implement", "success", None)
        .await;
    let summary: String = response.lines().take(3).collect::<Vec<_>>().join(" ");
    state.log(&format!("Implementation: {summary}"));

    // ── 4. Commit + push ─────────────────────────────────────────────────
    log_step(state, nats, "git.commit", "running", state_file).await;
    nats.publish_event("git.commit", "started", None).await;

    let _ = Command::new("git")
        .args(["add", "-A"])
        .current_dir(repo_dir)
        .output()
        .await;

    let diff_check = Command::new("git")
        .args(["diff", "--cached", "--quiet"])
        .current_dir(repo_dir)
        .status()
        .await;

    let nothing_to_commit = diff_check.map(|s| s.success()).unwrap_or(false);

    if nothing_to_commit {
        state.add_step("git.commit", "skipped", None, None);
        state.log("Nothing to commit");
    } else {
        let commit_msg = format!(
            "agent/{}: {}\n\nTask-ID: {}\nCo-authored-by: Clutter Agent <agent@clutter.local>",
            config.agent_id,
            &config.task_description.chars().take(72).collect::<String>(),
            config.task_id,
        );
        let commit_result = Command::new("git")
            .args(["commit", "-m", &commit_msg])
            .current_dir(repo_dir)
            .output()
            .await?;

        if !commit_result.status.success() {
            let err = String::from_utf8_lossy(&commit_result.stderr);
            state.add_step("git.commit", "failed", Some(err.to_string()), None);
            warn!("Git commit failed: {err}");
        } else {
            state.add_step("git.commit", "success", None, None);
        }

        let push_result = Command::new("git")
            .args(["push", "origin", &config.git_branch, "--force-with-lease"])
            .current_dir(repo_dir)
            .output()
            .await?;

        if !push_result.status.success() {
            let err = String::from_utf8_lossy(&push_result.stderr);
            state.log(&format!("WARNING: push failed -- {err}"));
            state.add_step("git.push", "failed", Some(err.to_string()), None);
        } else {
            state.log(&format!("Pushed branch {}", config.git_branch));
            state.add_step("git.push", "success", None, None);
        }
    }
    nats.publish_event("git.commit", "success", None).await;

    // ── 5. Create PR ─────────────────────────────────────────────────────
    log_step(state, nats, "gh.pr", "running", state_file).await;
    nats.publish_event("gh.pr", "started", None).await;

    let mut pr_url = String::new();
    if which("gh") {
        let pr_body = format!(
            "## Summary\n\n{}\n\n**Agent:** {}\n**Task ID:** {}\n\n*Created automatically by Clutter*",
            config.task_description, config.agent_id, config.task_id,
        );
        let pr_title = format!(
            "agent/{}: {}",
            config.agent_id,
            &config.task_description.chars().take(72).collect::<String>(),
        );
        let pr_output = Command::new("gh")
            .args([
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
            ])
            .current_dir(repo_dir)
            .output()
            .await?;

        let stdout = String::from_utf8_lossy(&pr_output.stdout);
        let stderr = String::from_utf8_lossy(&pr_output.stderr);
        if let Some(url) = stdout.lines().find(|l| l.starts_with("https://")) {
            pr_url = url.to_string();
            state.log(&format!("PR: {pr_url}"));
        } else {
            let reason = if !stderr.is_empty() {
                stderr.lines().next().unwrap_or("unknown").to_string()
            } else if !stdout.is_empty() {
                stdout.lines().next().unwrap_or("unknown").to_string()
            } else {
                "gh returned empty output".to_string()
            };
            state.log(&format!("PR creation failed: {reason}"));
            warn!("gh pr create failed: stdout={stdout}, stderr={stderr}");
        }
    }

    let pr_status = if pr_url.is_empty() {
        "skipped"
    } else {
        "success"
    };
    state.add_step("gh.pr", pr_status, None, None);
    nats.publish_event("gh.pr", pr_status, None).await;

    // Report back to control plane
    if !config.control_plane_url.is_empty() {
        let client = reqwest::Client::new();

        // PATCH task with PR URL and branch
        let patch_body = serde_json::json!({
            "pr_url": if pr_url.is_empty() { serde_json::Value::Null } else { serde_json::Value::String(pr_url.clone()) },
            "branch_name": config.git_branch,
        });
        let _ = client
            .patch(format!(
                "{}/api/tasks/{}",
                config.control_plane_url, config.task_id
            ))
            .json(&patch_body)
            .send()
            .await;

        // Write knowledge chunk
        let knowledge = serde_json::json!({
            "content": format!(
                "Task '{}' completed by {} on branch {}. PR: {}. Summary: {}",
                config.task_description, config.agent_id, config.git_branch,
                if pr_url.is_empty() { "none" } else { &pr_url },
                summary,
            ),
            "source": config.task_id,
            "tags": ["task", "success", &config.agent_id],
        });
        let _ = client
            .post(format!("{}/api/knowledge", config.control_plane_url))
            .json(&knowledge)
            .send()
            .await;
    }

    // ── 6. Done ──────────────────────────────────────────────────────────
    state.log(&format!(
        "Done. PR: {}",
        if pr_url.is_empty() {
            "none".to_string()
        } else {
            pr_url
        },
    ));
    nats.publish_conversation("system", "Task complete.").await;

    Ok(())
}

async fn log_step(
    state: &mut AgentState,
    nats: &mut NatsPublisher,
    step: &str,
    status: &str,
    state_file: &Path,
) {
    state.status = match status {
        "cloning" => "cloning",
        _ => "running",
    };
    state.current_step = Some(step.to_string());
    let msg = format!("Step: {step}");
    state.log(&msg);
    nats.buffer_log(&msg).await;
    let _ = state.write(state_file);
}

fn urlencoded(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' | '.' | '~' => c.to_string(),
            ' ' => "+".to_string(),
            _ => format!("%{:02X}", c as u32),
        })
        .collect()
}

fn which(cmd: &str) -> bool {
    std::process::Command::new("which")
        .arg(cmd)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}
