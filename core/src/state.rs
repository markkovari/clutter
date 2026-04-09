use serde::{Deserialize, Serialize};
use std::path::Path;

/// Top-level agent state, written to `/workspace/state.json` by the agent
/// runner and read by the control-plane to track progress.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentState {
    pub status: AgentStatus,
    pub current_step: Option<String>,
    pub steps: Vec<StepResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logs: Vec<String>,
    pub waiting_for: Option<String>,
    #[serde(default)]
    pub iteration: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Starting,
    Cloning,
    Running,
    WaitingForInput,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepResult {
    pub name: String,
    pub status: StepStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Pending,
    Running,
    Success,
    Failed,
    Skipped,
}

// ── Display ──────────────────────────────────────────────────────────────────

impl std::fmt::Display for AgentStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Starting => write!(f, "starting"),
            Self::Cloning => write!(f, "cloning"),
            Self::Running => write!(f, "running"),
            Self::WaitingForInput => write!(f, "waiting_for_input"),
            Self::Done => write!(f, "done"),
            Self::Failed => write!(f, "failed"),
        }
    }
}

impl std::fmt::Display for StepStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pending => write!(f, "pending"),
            Self::Running => write!(f, "running"),
            Self::Success => write!(f, "success"),
            Self::Failed => write!(f, "failed"),
            Self::Skipped => write!(f, "skipped"),
        }
    }
}

// ── Convenience methods ──────────────────────────────────────────────────────

impl AgentState {
    pub fn new() -> Self {
        Self {
            status: AgentStatus::Starting,
            current_step: None,
            steps: Vec::new(),
            logs: Vec::new(),
            waiting_for: None,
            iteration: 0,
            started_at: Some(chrono::Utc::now().to_rfc3339()),
            finished_at: None,
        }
    }

    pub fn add_step(
        &mut self,
        name: &str,
        status: StepStatus,
        error: Option<String>,
        duration: Option<f64>,
    ) {
        self.steps.push(StepResult {
            name: name.to_string(),
            status,
            error,
            duration_secs: duration,
        });
    }

    pub fn log(&mut self, msg: &str) {
        let line = format!("[{}] {msg}", chrono::Utc::now().format("%H:%M:%S"));
        eprintln!("{line}");
        self.logs.push(line);
        if self.logs.len() > 500 {
            self.logs.drain(..self.logs.len() - 500);
        }
    }

    pub fn finish(&mut self, status: AgentStatus) {
        self.status = status;
        self.finished_at = Some(chrono::Utc::now().to_rfc3339());
    }

    pub fn write(&self, path: &Path) -> anyhow::Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }
}

impl Default for AgentState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_agent_state_new() {
        let state = AgentState::new();
        assert_eq!(state.status, AgentStatus::Starting);
        assert!(state.steps.is_empty());
        assert!(state.logs.is_empty());
        assert!(state.started_at.is_some());
        assert!(state.finished_at.is_none());
        assert_eq!(state.iteration, 0);
        assert!(state.current_step.is_none());
        assert!(state.waiting_for.is_none());
    }

    #[test]
    fn test_add_step() {
        let mut state = AgentState::new();
        state.add_step("clone_repo", StepStatus::Success, None, Some(1.5));

        assert_eq!(state.steps.len(), 1);
        let step = &state.steps[0];
        assert_eq!(step.name, "clone_repo");
        assert_eq!(step.status, StepStatus::Success);
        assert!(step.error.is_none());
        assert_eq!(step.duration_secs, Some(1.5));
    }

    #[test]
    fn test_log_rotation() {
        let mut state = AgentState::new();
        for i in 0..501 {
            state.log(&format!("line {i}"));
        }

        assert_eq!(state.logs.len(), 500);
        // The first line (line 0) should have been dropped.
        assert!(!state.logs[0].contains("line 0"));
        assert!(state.logs[0].contains("line 1"));
        assert!(state.logs.last().unwrap().contains("line 500"));
    }

    #[test]
    fn test_finish() {
        let mut state = AgentState::new();
        assert_eq!(state.status, AgentStatus::Starting);
        assert!(state.finished_at.is_none());

        state.finish(AgentStatus::Done);

        assert_eq!(state.status, AgentStatus::Done);
        assert!(state.finished_at.is_some());
    }

    #[test]
    fn test_serialization_roundtrip() {
        let mut state = AgentState::new();
        state.add_step("build", StepStatus::Success, None, Some(2.0));
        state.add_step(
            "test",
            StepStatus::Failed,
            Some("assertion failed".into()),
            Some(0.3),
        );
        state.log("hello");
        state.status = AgentStatus::Running;
        state.iteration = 3;

        let json = serde_json::to_string(&state).expect("serialize");
        let deserialized: AgentState = serde_json::from_str(&json).expect("deserialize");

        assert_eq!(state, deserialized);
    }

    #[test]
    fn test_status_display() {
        // Display output should match the serde snake_case names.
        assert_eq!(AgentStatus::Starting.to_string(), "starting");
        assert_eq!(AgentStatus::Cloning.to_string(), "cloning");
        assert_eq!(AgentStatus::Running.to_string(), "running");
        assert_eq!(
            AgentStatus::WaitingForInput.to_string(),
            "waiting_for_input"
        );
        assert_eq!(AgentStatus::Done.to_string(), "done");
        assert_eq!(AgentStatus::Failed.to_string(), "failed");
    }

    #[test]
    fn test_step_status_display() {
        assert_eq!(StepStatus::Pending.to_string(), "pending");
        assert_eq!(StepStatus::Running.to_string(), "running");
        assert_eq!(StepStatus::Success.to_string(), "success");
        assert_eq!(StepStatus::Failed.to_string(), "failed");
        assert_eq!(StepStatus::Skipped.to_string(), "skipped");
    }

    #[test]
    fn test_serialization_skips_empty_logs() {
        let state = AgentState::new();
        assert!(state.logs.is_empty());

        let json = serde_json::to_string(&state).expect("serialize");
        let value: serde_json::Value = serde_json::from_str(&json).expect("parse");

        assert!(
            value.get("logs").is_none(),
            "expected 'logs' key to be absent when logs are empty, got: {json}"
        );
    }

    #[test]
    fn test_deserialize_missing_optional_fields() {
        // Minimal JSON: only required fields, omitting iteration, waiting_for,
        // started_at, and finished_at.
        let json = r#"{
            "status": "running",
            "current_step": null,
            "steps": []
        }"#;

        let state: AgentState = serde_json::from_str(json).expect("deserialize");

        assert_eq!(state.status, AgentStatus::Running);
        assert_eq!(state.iteration, 0);
        assert!(state.waiting_for.is_none());
        assert!(state.started_at.is_none());
        assert!(state.finished_at.is_none());
        assert!(state.logs.is_empty());
    }
}
