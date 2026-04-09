use anyhow::{Result, bail};
use std::path::{Path, PathBuf};

use crate::cmd::{self, which};
use crate::nats_client::NatsPublisher;
use crate::state::{AgentState, StepStatus};

use super::{Config, log_step, run_claude};

pub(crate) async fn step_helm_loop(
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
                StepStatus::Failed,
                Some(deploy_out.stderr.clone()),
                None,
            );
            nats.publish_event("helm.deploy", "failed", Some(&deploy_out.stderr))
                .await;
            state.log("Helm deploy failed");
        } else {
            state.add_step(
                &format!("helm.deploy.{iteration}"),
                StepStatus::Success,
                None,
                None,
            );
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
            state.add_step(
                &format!("helm.test.{iteration}"),
                StepStatus::Success,
                None,
                None,
            );
            nats.publish_event("helm.test", "success", None).await;
            state.log(&format!("Tests PASSED on iteration {iteration}"));
            return Ok(iteration);
        }

        state.add_step(
            &format!("helm.test.{iteration}"),
            StepStatus::Failed,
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
        state.add_step(
            &format!("claude.fix.{iteration}"),
            StepStatus::Success,
            None,
            None,
        );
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
