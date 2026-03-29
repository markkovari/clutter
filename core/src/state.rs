use serde::{Deserialize, Serialize};
use std::path::Path;

/// Top-level agent state, written to `/workspace/state.json` by the agent
/// runner and read by the control-plane to track progress.
#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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
