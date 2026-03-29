use std::path::Path;

use crate::cmd;
use crate::nats_client::NatsPublisher;
use crate::state::{AgentState, StepStatus};

use super::{Config, log_step, run_claude, urlencoded};

/// After PR creation, wait for CI checks and fix if they fail.
pub(crate) async fn step_ci_fix_loop(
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
                state.add_step(&format!("ci.wait.{round}"), StepStatus::Success, None, None);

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
                    StepStatus::Failed,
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
            state.add_step(&format!("ci.fix.{round}"), StepStatus::Success, None, None);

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
            state.add_step(&format!("ci.fix.{round}"), StepStatus::Failed, None, None);
            state.log("Claude fix attempt failed");
            return;
        }
    }
}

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
