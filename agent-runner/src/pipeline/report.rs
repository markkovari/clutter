use super::Config;

pub(crate) async fn step_report(config: &Config, summary: &str, pr_url: &str) {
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
