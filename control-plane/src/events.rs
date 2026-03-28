use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Event published by agents to NATS and stored in SurrealDB.
/// Matches the Phase 2 event schema from PHASE_2.md.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PipelineEvent {
    pub agent_id: String,
    pub task_id: String,
    /// Unique request ID for tracing a request across API → NATS → agent boundaries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub stage: String,
    pub status: EventStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    Started,
    Success,
    Failed,
    Waiting,
}

impl std::fmt::Display for EventStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EventStatus::Started => write!(f, "started"),
            EventStatus::Success => write!(f, "success"),
            EventStatus::Failed => write!(f, "failed"),
            EventStatus::Waiting => write!(f, "waiting"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deserialize_event_from_agent() {
        let json = r#"{
            "agent_id": "agent-1",
            "task_id": "task-123",
            "stage": "backend.build",
            "status": "success",
            "error": null,
            "timestamp": "2026-03-26T10:00:00Z"
        }"#;

        let event: PipelineEvent = serde_json::from_str(json).unwrap();
        assert_eq!(event.agent_id, "agent-1");
        assert_eq!(event.stage, "backend.build");
        assert_eq!(event.status, EventStatus::Success);
        assert!(event.error.is_none());
    }

    #[test]
    fn test_deserialize_event_with_error() {
        let json = r#"{
            "agent_id": "agent-1",
            "task_id": "task-456",
            "stage": "clone",
            "status": "failed",
            "error": "fatal: repository not found",
            "timestamp": "2026-03-26T10:00:00Z"
        }"#;

        let event: PipelineEvent = serde_json::from_str(json).unwrap();
        assert_eq!(event.status, EventStatus::Failed);
        assert_eq!(event.error.as_deref(), Some("fatal: repository not found"));
    }

    #[test]
    fn test_roundtrip_serialization() {
        let event = PipelineEvent {
            agent_id: "agent-2".into(),
            task_id: "task-789".into(),
            request_id: Some("req-abc123".into()),
            stage: "test.e2e".into(),
            status: EventStatus::Started,
            error: None,
            timestamp: Utc::now(),
        };

        let json = serde_json::to_string(&event).unwrap();
        let roundtripped: PipelineEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(event, roundtripped);
    }
}
