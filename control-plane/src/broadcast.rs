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
        role: String, // user | assistant | system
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn test_task_update_serialization() {
        let event = WsEvent::TaskUpdate {
            task_id: "task-001".into(),
            status: "completed".into(),
            pr_url: Some("https://github.com/org/repo/pull/42".into()),
            branch_name: Some("feat/awesome".into()),
        };

        let json: Value = serde_json::to_value(&event).unwrap();

        assert_eq!(json["type"], "task_update");
        assert_eq!(json["task_id"], "task-001");
        assert_eq!(json["status"], "completed");
        assert_eq!(json["pr_url"], "https://github.com/org/repo/pull/42");
        assert_eq!(json["branch_name"], "feat/awesome");
    }

    #[test]
    fn test_agent_status_serialization() {
        let event = WsEvent::AgentStatus {
            agent_id: "agent-a".into(),
            status: "running".into(),
            iteration: 3,
            current_step: Some("applying patch".into()),
        };

        let json: Value = serde_json::to_value(&event).unwrap();

        assert_eq!(json["type"], "agent_status");
        assert_eq!(json["agent_id"], "agent-a");
        assert_eq!(json["status"], "running");
        assert_eq!(json["iteration"], 3);
        assert_eq!(json["current_step"], "applying patch");
    }

    #[test]
    fn test_pipeline_event_serialization() {
        let event = WsEvent::PipelineEvent {
            agent_id: "agent-b".into(),
            task_id: "task-002".into(),
            stage: "test".into(),
            status: "failed".into(),
            error: Some("assertion failed".into()),
            timestamp: "2026-03-29T12:00:00Z".into(),
        };

        let json: Value = serde_json::to_value(&event).unwrap();

        assert_eq!(json["type"], "pipeline_event");
        assert_eq!(json["agent_id"], "agent-b");
        assert_eq!(json["task_id"], "task-002");
        assert_eq!(json["stage"], "test");
        assert_eq!(json["status"], "failed");
        assert_eq!(json["error"], "assertion failed");
        assert_eq!(json["timestamp"], "2026-03-29T12:00:00Z");
    }

    #[tokio::test]
    async fn test_broadcaster_send_receive() {
        let tx = new_broadcaster();
        let mut rx = tx.subscribe();

        let event = WsEvent::TaskUpdate {
            task_id: "task-003".into(),
            status: "queued".into(),
            pr_url: None,
            branch_name: None,
        };

        tx.send(event.clone()).expect("broadcast send failed");

        let received = rx.recv().await.expect("broadcast recv failed");
        let json: Value = serde_json::to_value(&received).unwrap();

        assert_eq!(json["type"], "task_update");
        assert_eq!(json["task_id"], "task-003");
        assert_eq!(json["status"], "queued");
        assert!(json["pr_url"].is_null());
        assert!(json["branch_name"].is_null());
    }
}
