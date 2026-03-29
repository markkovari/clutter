use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A project groups related tasks and provides a default repo URL.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, utoipa::ToSchema)]
pub struct Project {
    pub id: Option<String>,
    pub name: String,
    pub repo_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Project {
    pub fn new(name: impl Into<String>, repo_url: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            id: None,
            name: name.into(),
            repo_url: repo_url.into(),
            description: None,
            created_at: now,
            updated_at: now,
        }
    }
}

/// A unit of work that agents can claim and execute.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, utoipa::ToSchema)]
pub struct Task {
    pub id: Option<String>,
    pub description: String,
    /// Git repository URL the agent should clone and work in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_url: Option<String>,
    /// Project this task belongs to (optional for backward compat).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub status: TaskStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claimed_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// How many times this task has been attempted (incremented on each claim).
    #[serde(default, deserialize_with = "deser_u32_or_null")]
    pub attempts: u32,
    /// Maximum retry attempts before the task stays failed (0 = no retries).
    #[serde(
        default = "default_max_attempts",
        deserialize_with = "deser_u32_or_null_3"
    )]
    pub max_attempts: u32,
    /// Max Claude turns for this task (0 = use global default of 30).
    #[serde(default, deserialize_with = "deser_u32_or_null")]
    pub max_turns: u32,
    /// Wall-clock seconds the task ran (set on completion).
    #[serde(default, deserialize_with = "deser_u32_or_null")]
    pub duration_secs: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

fn default_max_attempts() -> u32 {
    3
}

fn deser_u32_or_null<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Option::<u32>::deserialize(d).map(|v| v.unwrap_or(0))
}

fn deser_u32_or_null_3<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Option::<u32>::deserialize(d).map(|v| v.unwrap_or(3))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Open,
    Claimed,
    InProgress,
    Done,
    Failed,
}

impl std::fmt::Display for TaskStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TaskStatus::Open => write!(f, "open"),
            TaskStatus::Claimed => write!(f, "claimed"),
            TaskStatus::InProgress => write!(f, "in_progress"),
            TaskStatus::Done => write!(f, "done"),
            TaskStatus::Failed => write!(f, "failed"),
        }
    }
}

impl Task {
    pub fn new(description: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            id: None,
            description: description.into(),
            repo_url: None,
            project_id: None,
            status: TaskStatus::Open,
            claimed_by: None,
            result: None,
            branch_name: None,
            pr_url: None,
            attempts: 0,
            max_attempts: 3,
            max_turns: 0,
            duration_secs: 0,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn with_repo(mut self, repo_url: impl Into<String>) -> Self {
        self.repo_url = Some(repo_url.into());
        self
    }

    pub fn with_project(mut self, project_id: impl Into<String>) -> Self {
        self.project_id = Some(project_id.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_task_new_defaults() {
        let t = Task::new("implement login feature");
        assert_eq!(t.status, TaskStatus::Open);
        assert!(t.claimed_by.is_none());
        assert!(t.id.is_none());
    }

    #[test]
    fn test_task_status_display() {
        assert_eq!(TaskStatus::Open.to_string(), "open");
        assert_eq!(TaskStatus::InProgress.to_string(), "in_progress");
        assert_eq!(TaskStatus::Done.to_string(), "done");
    }

    #[test]
    fn test_task_roundtrip() {
        let t = Task::new("test task");
        let json = serde_json::to_string(&t).unwrap();
        let t2: Task = serde_json::from_str(&json).unwrap();
        assert_eq!(t.description, t2.description);
        assert_eq!(t.status, t2.status);
    }
}
