use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

/// A single event pushed over WebSocket to the dashboard.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WsEvent {
    ConversationTurn {
        agent_id: String,
        task_id: String,
        role: String,  // user | assistant | system
        content: String,
        timestamp: String,
    },
    PipelineEvent {
        agent_id: String,
        task_id: String,
        stage: String,
        status: String,
        error: Option<String>,
        timestamp: String,
    },
    TaskUpdate {
        task_id: String,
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
        /// New log lines since last poll
        lines: Vec<String>,
    },
}

pub type Broadcaster = broadcast::Sender<WsEvent>;

pub fn new_broadcaster() -> Broadcaster {
    broadcast::channel::<WsEvent>(1024).0
}
