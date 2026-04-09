use std::path::Path;

use crate::cmd;
use crate::nats_client::NatsPublisher;
use crate::state::{AgentState, StepStatus};

use super::log_step;

/// Run build/test/lint commands from the recipe. If any fail, log but don't block.
pub(crate) async fn step_verify_with_recipe(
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
            state.add_step("verify", StepStatus::Skipped, None, None);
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

    let step_status = if all_passed {
        StepStatus::Success
    } else {
        StepStatus::Failed
    };
    let event_status = if all_passed { "success" } else { "failed" };
    state.add_step("verify", step_status, None, None);
    nats.publish_event("verify", event_status, None).await;
    state.log(&format!(
        "Verification {}",
        if all_passed {
            "passed"
        } else {
            "had failures (proceeding anyway)"
        }
    ));
}
