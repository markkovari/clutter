use std::path::Path;

use crate::nats_client::NatsPublisher;
use crate::state::{AgentState, StepStatus};

use super::{Config, run_claude};

/// Get the build recipe from knowledge, or discover it and store for future agents.
pub(crate) async fn step_get_build_recipe(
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
        if let Ok(resp) = reqwest::get(&url).await
            && let Ok(body) = resp.json::<serde_json::Value>().await
        {
            let items = body.get("items").and_then(|i| i.as_array());
            if let Some(items) = items {
                // Find recipe for this project's repo
                for item in items {
                    let content = item.get("content").and_then(|c| c.as_str()).unwrap_or("");
                    if !content.is_empty() {
                        state.log("Found build recipe in knowledge");
                        state.add_step("build_recipe", StepStatus::Success, None, None);
                        return content.to_string();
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
            if trimmed.starts_with('{') {
                trimmed.to_string()
            } else if let Some(start) = trimmed.find('{') {
                if let Some(end) = trimmed.rfind('}') {
                    trimmed[start..=end].to_string()
                } else {
                    trimmed.to_string()
                }
            } else {
                trimmed.to_string()
            }
        }
        Err(e) => {
            state.log(&format!("Recipe discovery failed: {e}"));
            state.add_step(
                "build_recipe",
                StepStatus::Failed,
                Some(e.to_string()),
                None,
            );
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

    state.add_step("build_recipe", StepStatus::Success, None, None);
    recipe
}
