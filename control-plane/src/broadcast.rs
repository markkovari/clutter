use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::resources::AgentResourceSnapshot;

/// A single event pushed over WebSocket to the dashboard.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsEvent {
    ConversationTurn {
        agent_id: String,
        task_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        request_id: Option<String>,
        role: String, // user | assistant | system
        content: String,
        timestamp: String,
    },
    PipelineEvent {
        agent_id: String,
        task_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        request_id: Option<String>,
        stage: String,
        status: String,
        error: Option<String>,
        timestamp: String,
    },
    TaskUpdate {
        task_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        request_id: Option<String>,
        status: String,
        pr_url: Option<String>,
        branch_name: Option<String>,
    },
    AgentStatus {
        agent_id: String,
        status: String,
        iteration: u32,
        current_step: Option<String>,
    },
    SystemLog {
        agent_id: String,
        task_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        request_id: Option<String>,
        /// New log lines since last poll
        lines: Vec<String>,
    },
    ResourceMetrics {
        system_cpu_pct: f32,
        system_memory_pct: f32,
        system_memory_used_mb: u64,
        system_memory_total_mb: u64,
        agents: Vec<AgentResourceSnapshot>,
        timestamp: String,
    },
}

pub type Broadcaster = broadcast::Sender<WsEvent>;

pub fn new_broadcaster() -> Broadcaster {
    broadcast::channel::<WsEvent>(1024).0
}
