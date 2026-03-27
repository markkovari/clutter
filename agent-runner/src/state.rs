use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct AgentState {
    pub status: &'static str,
    pub current_step: Option<String>,
    pub steps: Vec<Step>,
    pub logs: Vec<String>,
    pub waiting_for: Option<String>,
    pub iteration: u32,
    pub started_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub name: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u64>,
}

impl AgentState {
    pub fn new() -> Self {
        Self {
            status: "starting",
            current_step: None,
            steps: Vec::new(),
            logs: Vec::new(),
            waiting_for: None,
            iteration: 0,
            started_at: chrono::Utc::now().to_rfc3339(),
            finished_at: None,
        }
    }

    pub fn add_step(
        &mut self,
        name: &str,
        status: &'static str,
        error: Option<String>,
        duration: Option<u64>,
    ) {
        self.steps.push(Step {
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
        // Keep last 500 lines
        if self.logs.len() > 500 {
            self.logs.drain(..self.logs.len() - 500);
        }
    }

    pub fn finish(&mut self, status: &'static str) {
        self.status = status;
        self.finished_at = Some(chrono::Utc::now().to_rfc3339());
    }

    pub fn write(&self, path: &Path) -> anyhow::Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }
}
