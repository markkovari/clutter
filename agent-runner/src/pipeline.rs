use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::time::Instant;
use tracing::warn;

use crate::cmd::{self, cluster_reachable, which};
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

// ── Pipeline steps ───────────────────────────────────────────────────────────

async fn run_pipeline(
    config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
) -> Result<()> {
    // ── 1. Clone ─────────────────────────────────────────────────────────
    step_clone(config, state, state_file, repo_dir, nats).await?;

    // ── 2. K8s namespace provisioning (optional) ─────────────────────────
    // Check if K8s cluster is actually reachable (not just binary exists)
    let has_kubectl = which("kubectl") && cluster_reachable().await;
    let has_helm = which("helm") && has_kubectl;
    if has_kubectl {
        step_k8s_provision(config, state, state_file, nats).await;
    } else {
        state.log("kubectl not available — skipping K8s provisioning");
        state.add_step("k8s.provision", "skipped", None, None);
    }

    // ── 3. Query knowledge ───────────────────────────────────────────────
    let knowledge_context = step_knowledge_query(config, state).await;

    // ── 3b. Get or discover build recipe ─────────────────────────────────
    let build_recipe = step_get_build_recipe(config, state, repo_dir, nats).await;

    // ── 4. Claude implements the task ────────────────────────────────────
    let summary = step_claude_implement(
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
        step_docker_build(config, state, state_file, repo_dir, nats).await?
    } else {
        state.add_step("docker.build", "skipped", None, None);
        state.log("No Dockerfile or Docker unavailable — skipping image build");
        ("node:22-alpine".to_string(), "latest".to_string())
    };

    // ── 6. Helm deploy + test loop (optional) ────────────────────────────
    let mut iteration = 0u32;
    if has_helm && has_kubectl {
        iteration = step_helm_loop(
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
        state.add_step("helm.test", "skipped", None, None);
    }

    // ── 7. Local verification using build recipe ──────────────────────────
    if !build_recipe.is_empty() {
        step_verify_with_recipe(state, state_file, repo_dir, nats, &build_recipe).await;
    }

    // ── 8. Commit + push ─────────────────────────────────────────────────
    step_git_commit_push(config, state, state_file, repo_dir, nats, iteration).await;

    // ── 8. Create PR ─────────────────────────────────────────────────────
    let pr_url = step_create_pr(config, state, state_file, repo_dir, nats, iteration).await;

    // ── 9. Wait for CI + fix if red ────────────────────────────────────
    if !pr_url.is_empty() && which("gh") {
        step_ci_fix_loop(config, state, state_file, repo_dir, nats, &pr_url).await;
    }

    // ── 10. Report to control plane ──────────────────────────────────────
    step_report(config, &summary, &pr_url).await;

    // ── 11. K8s teardown ─────────────────────────────────────────────────
    if has_kubectl {
        let _ = cmd::run(
            "kubectl",
            &["delete", "namespace", &config.k8s_namespace, "--wait=false"],
            None,
        )
        .await;
        state.add_step("k8s.teardown", "success", None, None);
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

// ── Step implementations ─────────────────────────────────────────────────────

async fn step_clone(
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
        state.add_step("clone", "failed", Some(out.stderr.clone()), None);
        nats.publish_event("clone", "failed", Some(&out.stderr))
            .await;
        bail!("{}", out.stderr);
    }

    state.add_step("clone", "success", None, Some(t0.elapsed().as_secs()));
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

async fn step_k8s_provision(
    config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    nats: &mut NatsPublisher,
) {
    log_step(state, nats, "k8s.provision", "running", state_file).await;
    nats.publish_event("k8s.provision", "started", None).await;
    state.log(&format!(
        "Provisioning K8s namespace: {}",
        config.k8s_namespace
    ));

    let _ = cmd::run(
        "kubectl",
        &["create", "namespace", &config.k8s_namespace],
        None,
    )
    .await;

    let _ = cmd::run(
        "kubectl",
        &[
            "label",
            "namespace",
            &config.k8s_namespace,
            &format!("clutter/agent-id={}", config.agent_id),
            "clutter/managed=true",
            "--overwrite",
        ],
        None,
    )
    .await;

    state.add_step("k8s.provision", "success", None, None);
    nats.publish_event("k8s.provision", "success", None).await;
    state.log("Namespace ready");
}

async fn step_knowledge_query(config: &Config, state: &mut AgentState) -> String {
    let context = if !config.control_plane_url.is_empty() {
        let url = format!(
            "{}/api/knowledge/search?q={}&limit=5",
            config.control_plane_url,
            urlencoded(&config.task_description)
        );
        match reqwest::get(&url).await {
            Ok(r) if r.status().is_success() => r.text().await.unwrap_or_else(|_| "[]".to_string()),
            _ => "[]".to_string(),
        }
    } else {
        "[]".to_string()
    };
    state.add_step("knowledge.query", "success", None, None);
    state.log("Knowledge context fetched");
    context
}

async fn step_claude_implement(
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
            "failed",
            Some("Empty output".into()),
            None,
        );
        nats.publish_event("claude.implement", "failed", Some("Empty output"))
            .await;
        bail!("Claude returned empty output — check authentication");
    }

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
    Ok(summary)
}

async fn step_docker_build(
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
        state.add_step("docker.build", "failed", Some(out.stderr.clone()), None);
        nats.publish_event("docker.build", "failed", Some(&out.stderr))
            .await;
        bail!("Docker build failed: {}", out.stderr);
    }

    // Best-effort push
    let _ = cmd::run("docker", &["push", &full_tag], None).await;

    state.add_step(
        "docker.build",
        "success",
        None,
        Some(t0.elapsed().as_secs()),
    );
    nats.publish_event("docker.build", "success", None).await;
    state.log(&format!("Image built: {full_tag}"));

    let (repo, tag) = full_tag
        .rsplit_once(':')
        .map(|(r, t)| (r.to_string(), t.to_string()))
        .unwrap_or((full_tag.clone(), "latest".into()));
    Ok((repo, tag))
}

async fn step_helm_loop(
    config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
    image_repo: &mut String,
    image_tag: &mut String,
) -> Result<u32> {
    // Detect values file
    let values_file = if !config.helm_values.is_empty() {
        let p = PathBuf::from(&config.helm_values);
        if p.exists() {
            Some(p)
        } else {
            let rp = repo_dir.join(&config.helm_values);
            if rp.exists() { Some(rp) } else { None }
        }
    } else {
        ["helm-values.yaml", "values.yaml"]
            .iter()
            .map(|f| repo_dir.join(f))
            .find(|p| p.exists())
    };

    let mut iteration = 0u32;

    while iteration < config.max_retries {
        iteration += 1;
        state.iteration = iteration;
        state.log(&format!(
            "=== Helm iteration {iteration} / {} ===",
            config.max_retries
        ));

        // ── Deploy ───────────────────────────────────────────────────────
        log_step(
            state,
            nats,
            &format!("helm.deploy.{iteration}"),
            "running",
            state_file,
        )
        .await;
        nats.publish_event("iteration", "started", None).await;

        let set_repo = format!("app.image.repository={image_repo}");
        let set_tag = format!("app.image.tag={image_tag}");
        let values_str = values_file
            .as_ref()
            .map(|vf| vf.to_string_lossy().to_string());

        let mut helm_args = vec![
            "upgrade",
            "--install",
            "app",
            &config.helm_chart,
            "--namespace",
            &config.k8s_namespace,
            "--wait",
            "--timeout",
            "5m",
            "--set",
            &set_repo,
            "--set",
            &set_tag,
            "--set",
            "test.enabled=true",
        ];
        if let Some(ref vs) = values_str {
            helm_args.push("-f");
            helm_args.push(vs);
        }

        let deploy_out = cmd::run("helm", &helm_args, None).await?;
        if !deploy_out.success {
            state.add_step(
                &format!("helm.deploy.{iteration}"),
                "failed",
                Some(deploy_out.stderr.clone()),
                None,
            );
            nats.publish_event("helm.deploy", "failed", Some(&deploy_out.stderr))
                .await;
            state.log("Helm deploy failed");
        } else {
            state.add_step(&format!("helm.deploy.{iteration}"), "success", None, None);
            nats.publish_event("helm.deploy", "success", None).await;
        }

        // ── Test ─────────────────────────────────────────────────────────
        log_step(
            state,
            nats,
            &format!("helm.test.{iteration}"),
            "running",
            state_file,
        )
        .await;
        nats.publish_event("helm.test", "started", None).await;

        let test_out = cmd::run(
            "helm",
            &[
                "test",
                "app",
                "--namespace",
                &config.k8s_namespace,
                "--logs",
            ],
            None,
        )
        .await?;

        // Collect pod logs for debugging
        let pod_logs = cmd::run(
            "kubectl",
            &[
                "logs",
                "-n",
                &config.k8s_namespace,
                "-l",
                "app.kubernetes.io/name=app",
                "--tail=100",
                "--prefix",
            ],
            None,
        )
        .await
        .map(|o| o.stdout)
        .unwrap_or_default();

        if test_out.success {
            state.add_step(&format!("helm.test.{iteration}"), "success", None, None);
            nats.publish_event("helm.test", "success", None).await;
            state.log(&format!("Tests PASSED on iteration {iteration}"));
            return Ok(iteration);
        }

        state.add_step(
            &format!("helm.test.{iteration}"),
            "failed",
            Some(test_out.stderr.clone()),
            None,
        );
        nats.publish_event("helm.test", "failed", Some(&test_out.stderr))
            .await;
        state.log("Tests FAILED — asking Claude to fix");

        // ── Claude fix ───────────────────────────────────────────────────
        log_step(
            state,
            nats,
            &format!("claude.fix.{iteration}"),
            "running",
            state_file,
        )
        .await;

        let fix_prompt = format!(
            "Fix failing helm tests. Task: {}\n\n\
             helm test output, iteration {iteration}:\n{}\n\n\
             Pod logs:\n{}\n\n\
             Repository: {}\n\
             Iteration {iteration} of {}.\n\n\
             Diagnose and fix -- minimal change to pass. Summarize what you changed.",
            config.task_description,
            test_out.stderr,
            pod_logs,
            repo_dir.display(),
            config.max_retries,
        );

        let fix_response = run_claude(repo_dir, &fix_prompt, nats)
            .await
            .unwrap_or_default();
        state.add_step(&format!("claude.fix.{iteration}"), "success", None, None);
        let fix_summary: String = fix_response.lines().take(2).collect::<Vec<_>>().join(" ");
        state.log(&format!("Fix: {fix_summary}"));

        // Rebuild image if Dockerfile exists
        if repo_dir.join("Dockerfile").exists() && which("docker") {
            let sha = cmd::run("git", &["rev-parse", "--short", "HEAD"], Some(repo_dir))
                .await
                .map(|o| o.stdout.trim().to_string())
                .unwrap_or_else(|_| "latest".into());
            let new_tag = format!(
                "{}/{}/app:{}-fix{iteration}-{sha}",
                config.image_registry, config.k8s_namespace, config.agent_id
            );
            let _ = cmd::run(
                "docker",
                &["build", "-t", &new_tag, &repo_dir.to_string_lossy()],
                None,
            )
            .await;
            let _ = cmd::run("docker", &["push", &new_tag], None).await;
            if let Some((r, t)) = new_tag.rsplit_once(':') {
                *image_repo = r.to_string();
                *image_tag = t.to_string();
            }
        }
    }

    bail!(
        "All {} iterations exhausted without passing tests",
        config.max_retries
    );
}

async fn step_git_commit_push(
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
        state.add_step("git.commit", "skipped", None, None);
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
            Ok(o) if o.success => state.add_step("git.commit", "success", None, None),
            Ok(o) => {
                state.add_step("git.commit", "failed", Some(o.stderr.clone()), None);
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
                state.add_step("git.push", "success", None, None);
            }
            Ok(o) => {
                state.log(&format!("WARNING: push failed -- {}", o.stderr));
                state.add_step("git.push", "failed", Some(o.stderr), None);
            }
            Err(e) => state.log(&format!("WARNING: push error -- {e}")),
        }
    }
    nats.publish_event("git.commit", "success", None).await;
}

async fn step_create_pr(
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

    let pr_status = if pr_url.is_empty() {
        "skipped"
    } else {
        "success"
    };
    state.add_step("gh.pr", pr_status, None, None);
    nats.publish_event("gh.pr", pr_status, None).await;
    pr_url
}

async fn step_report(config: &Config, summary: &str, pr_url: &str) {
    if config.control_plane_url.is_empty() {
        return;
    }
    let client = reqwest::Client::new();

    // PATCH task with PR URL and branch
    let patch_body = serde_json::json!({
        "pr_url": if pr_url.is_empty() { serde_json::Value::Null } else { serde_json::Value::String(pr_url.to_string()) },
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
            if pr_url.is_empty() { "none" } else { pr_url },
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

// ── Local verification before push ───────────────────────────────────────────

/// Have Claude read the CI config and run the same checks locally.
/// If checks fail, Claude fixes them before we push.
async fn step_local_verify_and_fix(
    _config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
) {
    const MAX_FIX_ROUNDS: u32 = 3;

    log_step(state, nats, "verify", "running", state_file).await;
    nats.publish_event("verify", "started", None).await;
    state.log("Running local verification (CI steps)...");

    let verify_prompt = "\
Read the CI configuration in .github/workflows/ and run the SAME checks locally. \
Do NOT skip any step that CI would run. Typical steps include: \
formatting checks, linting, type checking, compilation, and tests. \
\n\n\
Run each check command. If any fail, fix the code and re-run until all pass. \
Do NOT modify the CI config itself — fix the code to pass the existing CI. \
\n\n\
Report which checks you ran and their results.";

    for round in 1..=MAX_FIX_ROUNDS {
        state.log(&format!("Verify round {round}/{MAX_FIX_ROUNDS}"));

        match run_claude(repo_dir, verify_prompt, nats).await {
            Ok(response) => {
                // Check if Claude reported all passing
                let lower = response.to_lowercase();
                if lower.contains("all pass")
                    || lower.contains("all checks pass")
                    || (lower.contains("success") && !lower.contains("fail"))
                {
                    state.add_step("verify", "success", None, None);
                    nats.publish_event("verify", "success", None).await;
                    state.log("Local verification passed");
                    return;
                }

                if round < MAX_FIX_ROUNDS {
                    state.log("Verify found issues — Claude is fixing...");
                } else {
                    state.log("Verify issues remain after max fix rounds — proceeding anyway");
                }
            }
            Err(e) => {
                state.log(&format!("Verify failed: {e}"));
                break;
            }
        }
    }

    state.add_step("verify", "done", None, None);
    nats.publish_event("verify", "done", None).await;
}

// ── CI check + fix loop ─────────────────────────────────────────────────────

/// After PR creation, wait for CI checks and fix if they fail.
async fn step_ci_fix_loop(
    config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
    _pr_url: &str,
) {
    const MAX_CI_ROUNDS: u32 = 3;
    const POLL_INTERVAL_SECS: u64 = 30;
    const MAX_WAIT_SECS: u64 = 600; // 10 min max wait per round

    for round in 1..=MAX_CI_ROUNDS {
        log_step(
            state,
            nats,
            &format!("ci.wait.{round}"),
            "running",
            state_file,
        )
        .await;
        state.log(&format!(
            "Waiting for CI checks (round {round}/{MAX_CI_ROUNDS})..."
        ));

        // Poll gh pr checks until all complete
        let mut elapsed = 0u64;
        let ci_passed = loop {
            if elapsed >= MAX_WAIT_SECS {
                state.log("CI wait timeout — proceeding");
                break false;
            }

            tokio::time::sleep(std::time::Duration::from_secs(POLL_INTERVAL_SECS)).await;
            elapsed += POLL_INTERVAL_SECS;

            let out = cmd::run(
                "gh",
                &[
                    "pr",
                    "checks",
                    &config.git_branch,
                    "--json",
                    "name,state,conclusion",
                ],
                Some(repo_dir),
            )
            .await;
            let text = match out {
                Ok(o) if o.success => o.stdout,
                _ => continue,
            };

            let checks: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap_or_default();
            if checks.is_empty() {
                continue;
            }

            let all_complete = checks
                .iter()
                .all(|c| c.get("state").and_then(|s| s.as_str()) == Some("COMPLETED"));
            if !all_complete {
                continue;
            }

            let all_passed = checks.iter().all(|c| {
                let conclusion = c.get("conclusion").and_then(|s| s.as_str()).unwrap_or("");
                conclusion == "SUCCESS" || conclusion == "SKIPPED" || conclusion == "NEUTRAL"
            });

            if all_passed {
                state.log("CI passed!");
                state.add_step(&format!("ci.wait.{round}"), "success", None, None);

                // Auto-merge if AUTO_MERGE env is set
                if std::env::var("AUTO_MERGE").unwrap_or_default() == "true" {
                    state.log("Auto-merging PR...");
                    let merge_out = cmd::run(
                        "gh",
                        &[
                            "pr",
                            "merge",
                            &config.git_branch,
                            "--squash",
                            "--delete-branch",
                        ],
                        Some(repo_dir),
                    )
                    .await;
                    match merge_out {
                        Ok(o) if o.success => state.log("PR auto-merged"),
                        Ok(o) => state.log(&format!(
                            "Auto-merge failed: {}",
                            o.stderr.chars().take(100).collect::<String>()
                        )),
                        Err(e) => state.log(&format!("Auto-merge error: {e}")),
                    }
                } else {
                    state.log("CI green — PR ready for review");
                }

                break true;
            } else {
                // CI failed — collect failure info
                let failed: Vec<String> = checks
                    .iter()
                    .filter(|c| {
                        let conc = c.get("conclusion").and_then(|s| s.as_str()).unwrap_or("");
                        conc == "FAILURE" || conc == "ERROR"
                    })
                    .map(|c| {
                        c.get("name")
                            .and_then(|n| n.as_str())
                            .unwrap_or("unknown")
                            .to_string()
                    })
                    .collect();
                state.log(&format!("CI failed: {}", failed.join(", ")));
                state.add_step(
                    &format!("ci.wait.{round}"),
                    "failed",
                    Some(failed.join(", ")),
                    None,
                );
                break false;
            }
        };

        if ci_passed {
            return;
        }

        if round >= MAX_CI_ROUNDS {
            state.log("CI fix attempts exhausted");
            return;
        }

        // Get CI failure logs
        log_step(
            state,
            nats,
            &format!("ci.fix.{round}"),
            "running",
            state_file,
        )
        .await;

        let log_out = cmd::run(
            "gh",
            &["run", "view", "--log-failed", "--json", "jobs"],
            Some(repo_dir),
        )
        .await;
        let failure_logs = match log_out {
            Ok(o) => o.stdout.chars().take(2000).collect::<String>(),
            Err(_) => "Could not fetch CI logs".to_string(),
        };

        // Query knowledge for known error fixes before asking Claude
        let known_fixes = query_error_fixes(config, &failure_logs).await;
        let known_fixes_context = if known_fixes.is_empty() {
            String::new()
        } else {
            format!(
                "\n\nKnown fixes from previous agents:\n{}\n\nTry these fixes first.",
                known_fixes
            )
        };

        let fix_prompt = format!(
            "The CI checks failed on the PR for branch '{}'. Fix the failures.\n\n\
             Failed CI output:\n{}\n\n\
             Repository: {}\n\
             Round {round} of {MAX_CI_ROUNDS}.{}\n\n\
             Diagnose and fix the CI failures. Make minimal changes.",
            config.git_branch,
            failure_logs,
            repo_dir.display(),
            known_fixes_context,
        );

        if let Ok(response) = run_claude(repo_dir, &fix_prompt, nats).await {
            state.add_step(&format!("ci.fix.{round}"), "success", None, None);

            // Store error+fix pair in knowledge for future agents
            store_error_fix(config, &failure_logs, &response).await;

            // Commit and push the fix
            let _ = cmd::run("git", &["add", "-A"], Some(repo_dir)).await;
            let commit_msg = format!("fix: CI failure (round {round})");
            let _ = cmd::run("git", &["commit", "-m", &commit_msg], Some(repo_dir)).await;
            let _ = cmd::run(
                "git",
                &["push", "origin", &config.git_branch, "--force-with-lease"],
                Some(repo_dir),
            )
            .await;
            state.log(&format!("Pushed CI fix (round {round})"));
        } else {
            state.add_step(&format!("ci.fix.{round}"), "failed", None, None);
            state.log("Claude fix attempt failed");
            return;
        }
    }
}

// ── Error learning ───────────────────────────────────────────────────────────

/// Query knowledge for known fixes matching this error pattern.
async fn query_error_fixes(config: &Config, error_output: &str) -> String {
    if config.control_plane_url.is_empty() {
        return String::new();
    }
    // Extract a short error signature for search
    let signature: String = error_output
        .lines()
        .filter(|l| {
            let lower = l.to_lowercase();
            lower.contains("error") || lower.contains("fail") || lower.contains("warning")
        })
        .take(3)
        .collect::<Vec<_>>()
        .join(" ");

    if signature.is_empty() {
        return String::new();
    }

    let encoded = urlencoded(&signature);
    let url = format!(
        "{}/api/knowledge/search?q={}&limit=3",
        config.control_plane_url, encoded
    );
    match reqwest::get(&url).await {
        Ok(resp) => {
            let chunks: Vec<serde_json::Value> = resp.json().await.unwrap_or_default();
            chunks
                .iter()
                .filter(|c| c.get("kind").and_then(|k| k.as_str()) == Some("error_fix"))
                .map(|c| c.get("content").and_then(|v| v.as_str()).unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n---\n")
        }
        Err(_) => String::new(),
    }
}

/// Store an error+fix pair in knowledge for future agents.
async fn store_error_fix(config: &Config, error_output: &str, fix_description: &str) {
    if config.control_plane_url.is_empty() {
        return;
    }
    // Extract error signature (first 3 error lines)
    let error_sig: String = error_output
        .lines()
        .filter(|l| {
            let lower = l.to_lowercase();
            lower.contains("error") || lower.contains("fail")
        })
        .take(3)
        .collect::<Vec<_>>()
        .join("\n");

    if error_sig.is_empty() {
        return;
    }

    let fix_summary: String = fix_description
        .lines()
        .take(5)
        .collect::<Vec<_>>()
        .join("\n");

    let content = serde_json::json!({
        "error_pattern": error_sig,
        "fix": fix_summary,
    })
    .to_string();

    let knowledge = serde_json::json!({
        "content": content,
        "source": "ci_fix",
        "tags": ["error_fix", "ci"],
        "agent_id": config.agent_id,
        "role": "system",
        "kind": "error_fix",
    });

    let client = reqwest::Client::new();
    let _ = client
        .post(format!("{}/api/knowledge", config.control_plane_url))
        .json(&knowledge)
        .send()
        .await;
}

// ── Helpers ──────────────────────────────────────────────────────────────────

// ── Local verification with build recipe ──────────────────────────────────────

/// Run build/test/lint commands from the recipe. If any fail, log but don't block.
async fn step_verify_with_recipe(
    state: &mut AgentState,
    state_file: &Path,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
    recipe_json: &str,
) {
    log_step(state, nats, "verify", "running", state_file).await;
    nats.publish_event("verify", "started", None).await;
    state.log("Running local verification from build recipe...");

    let recipe: serde_json::Value = match serde_json::from_str(recipe_json) {
        Ok(v) => v,
        Err(_) => {
            state.log("Build recipe is not valid JSON — skipping verification");
            state.add_step("verify", "skipped", None, None);
            return;
        }
    };

    let mut all_passed = true;

    // Run each command category: lint, typecheck, build, test
    for category in ["lint", "typecheck", "build", "test"] {
        let commands = recipe
            .get(category)
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        for cmd_val in &commands {
            let cmd_str = cmd_val.as_str().unwrap_or("");
            if cmd_str.is_empty() {
                continue;
            }

            state.log(&format!("verify: {cmd_str}"));

            // Split into program + args
            let parts: Vec<&str> = cmd_str.split_whitespace().collect();
            if parts.is_empty() {
                continue;
            }

            let out = cmd::run(parts[0], &parts[1..], Some(repo_dir)).await;
            match out {
                Ok(o) if o.success => {
                    state.log(&format!("  OK: {}", parts[0]));
                }
                Ok(o) => {
                    state.log(&format!(
                        "  FAIL: {}\n{}",
                        parts[0],
                        o.stderr.chars().take(300).collect::<String>()
                    ));
                    all_passed = false;
                }
                Err(e) => {
                    state.log(&format!("  ERROR: {}: {e}", parts[0]));
                    all_passed = false;
                }
            }
        }
    }

    let status = if all_passed { "success" } else { "failed" };
    state.add_step("verify", status, None, None);
    nats.publish_event("verify", status, None).await;
    state.log(&format!(
        "Verification {}",
        if all_passed {
            "passed"
        } else {
            "had failures (proceeding anyway)"
        }
    ));
}

// ── Build recipe discovery ────────────────────────────────────────────────────

/// Get the build recipe from knowledge, or discover it and store for future agents.
async fn step_get_build_recipe(
    config: &Config,
    state: &mut AgentState,
    repo_dir: &Path,
    nats: &mut NatsPublisher,
) -> String {
    state.log("Looking for build recipe in knowledge...");

    // Try to fetch existing recipe from control-plane
    if !config.control_plane_url.is_empty() {
        let url = format!(
            "{}/api/knowledge/browse?tag=build_recipe&limit=5",
            config.control_plane_url
        );
        if let Ok(resp) = reqwest::get(&url).await {
            if let Ok(body) = resp.json::<serde_json::Value>().await {
                let items = body.get("items").and_then(|i| i.as_array());
                if let Some(items) = items {
                    // Find recipe for this project's repo
                    for item in items {
                        let content = item.get("content").and_then(|c| c.as_str()).unwrap_or("");
                        if !content.is_empty() {
                            state.log("Found build recipe in knowledge");
                            state.add_step("build_recipe", "cached", None, None);
                            return content.to_string();
                        }
                    }
                }
            }
        }
    }

    // No recipe found — ask Claude to discover it
    state.log("No build recipe found — discovering from repo...");

    let discover_prompt = format!(
        "Look at this repository at {} and figure out how to build, test, and lint it.\n\n\
         Check these files (if they exist):\n\
         - .github/workflows/ (CI configuration — the source of truth)\n\
         - Makefile, justfile, Taskfile.yml\n\
         - package.json scripts section\n\
         - Cargo.toml\n\
         - go.mod\n\
         - *.csproj, *.sln\n\
         - docker-compose.yml (for test services)\n\n\
         Return ONLY a JSON object with this structure (no markdown, no explanation):\n\
         {{\n\
           \"language\": \"rust\",\n\
           \"build\": [\"cargo build --workspace\"],\n\
           \"test\": [\"cargo test --workspace\"],\n\
           \"lint\": [\"cargo clippy --workspace\", \"cargo fmt --check\"],\n\
           \"typecheck\": [],\n\
           \"services\": [\"docker compose up -d nats surrealdb\"],\n\
           \"notes\": \"any important build notes\"\n\
         }}",
        repo_dir.display()
    );

    let recipe = match run_claude(repo_dir, &discover_prompt, nats).await {
        Ok(response) => {
            // Try to extract JSON from response
            let trimmed = response.trim();
            let json_str = if trimmed.starts_with('{') {
                trimmed.to_string()
            } else if let Some(start) = trimmed.find('{') {
                if let Some(end) = trimmed.rfind('}') {
                    trimmed[start..=end].to_string()
                } else {
                    trimmed.to_string()
                }
            } else {
                trimmed.to_string()
            };
            json_str
        }
        Err(e) => {
            state.log(&format!("Recipe discovery failed: {e}"));
            state.add_step("build_recipe", "failed", Some(e.to_string()), None);
            return String::new();
        }
    };

    // Store the recipe for future agents
    if !config.control_plane_url.is_empty() && !recipe.is_empty() {
        let client = reqwest::Client::new();
        let knowledge = serde_json::json!({
            "content": recipe,
            "source": "discovery",
            "tags": ["build_recipe"],
            "agent_id": config.agent_id,
            "role": "system",
            "project_id": null,  // TODO: pass project_id through config
            "kind": "build_recipe",
        });
        let _ = client
            .post(format!("{}/api/knowledge", config.control_plane_url))
            .json(&knowledge)
            .send()
            .await;
        state.log("Build recipe stored in knowledge");
    }

    state.add_step("build_recipe", "discovered", None, None);
    recipe
}

/// Run Claude CLI and return the response text.
async fn run_claude(cwd: &Path, prompt: &str, nats: &mut NatsPublisher) -> Result<String> {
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
        bail!("Claude auth failed — ensure credentials are available: {stderr}");
    }

    if !output.status.success() || response.trim().is_empty() {
        let err = if response.trim().is_empty() && stderr.is_empty() {
            "Claude returned empty output".to_string()
        } else {
            format!("Claude failed: {stderr}")
        };
        bail!("{err}");
    }

    nats.publish_conversation("assistant", &response).await;
    Ok(response)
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
