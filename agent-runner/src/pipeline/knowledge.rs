use crate::state::{AgentState, StepStatus};

use super::{Config, urlencoded};

pub(crate) async fn step_knowledge_query(config: &Config, state: &mut AgentState) -> String {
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
    state.add_step("knowledge.query", StepStatus::Success, None, None);
    state.log("Knowledge context fetched");
    context
}
