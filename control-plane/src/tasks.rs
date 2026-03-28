use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A project groups related tasks and provides a default repo URL.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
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
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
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
    /// Earliest time this task can be claimed again (exponential backoff after failure).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after: Option<DateTime<Utc>>,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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
            retry_after: None,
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

    /// Returns true if this task is eligible for claiming right now.
    /// A task with a `retry_after` in the future is still in its backoff window.
    pub fn is_claimable(&self) -> bool {
        self.status == TaskStatus::Open
            && self
                .retry_after
                .map_or(true, |ra| Utc::now() >= ra)
    }

    /// Compute the `retry_after` timestamp for exponential backoff.
    /// Backoff schedule: attempt 1 → 1 min, attempt 2 → 5 min, attempt 3+ → 15 min.
    pub fn backoff_until(attempts: u32) -> DateTime<Utc> {
        let delay_secs = match attempts {
            0 | 1 => 60,       // 1 minute
            2 => 300,          // 5 minutes
            _ => 900,          // 15 minutes
        };
        Utc::now() + chrono::Duration::seconds(delay_secs)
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
        assert!(t.retry_after.is_none());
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
        assert_eq!(t.retry_after, None);
    }

    #[test]
    fn test_backoff_schedule() {
        let now = Utc::now();

        // Attempt 1 → ~1 minute
        let ra1 = Task::backoff_until(1);
        let diff1 = (ra1 - now).num_seconds();
        assert!(diff1 >= 59 && diff1 <= 61, "attempt 1 backoff should be ~60s, got {diff1}s");

        // Attempt 2 → ~5 minutes
        let ra2 = Task::backoff_until(2);
        let diff2 = (ra2 - now).num_seconds();
        assert!(diff2 >= 299 && diff2 <= 301, "attempt 2 backoff should be ~300s, got {diff2}s");

        // Attempt 3+ → ~15 minutes
        let ra3 = Task::backoff_until(3);
        let diff3 = (ra3 - now).num_seconds();
        assert!(diff3 >= 899 && diff3 <= 901, "attempt 3 backoff should be ~900s, got {diff3}s");

        // Higher attempts still cap at 15 minutes
        let ra5 = Task::backoff_until(5);
        let diff5 = (ra5 - now).num_seconds();
        assert!(diff5 >= 899 && diff5 <= 901, "attempt 5 backoff should be ~900s, got {diff5}s");
    }

    #[test]
    fn test_is_claimable_no_backoff() {
        let t = Task::new("claimable task");
        assert!(t.is_claimable());
    }

    #[test]
    fn test_is_claimable_future_retry_after() {
        let mut t = Task::new("backoff task");
        t.retry_after = Some(Utc::now() + chrono::Duration::seconds(300));
        // Task is open but retry_after is in the future → not claimable
        assert!(!t.is_claimable());
    }

    #[test]
    fn test_is_claimable_past_retry_after() {
        let mut t = Task::new("ready task");
        t.retry_after = Some(Utc::now() - chrono::Duration::seconds(10));
        // retry_after is in the past → claimable
        assert!(t.is_claimable());
    }

    #[test]
    fn test_is_claimable_wrong_status() {
        let mut t = Task::new("done task");
        t.status = TaskStatus::Done;
        assert!(!t.is_claimable());
    }

    #[test]
    fn test_retry_after_roundtrip() {
        let mut t = Task::new("retry task");
        t.retry_after = Some(Utc::now() + chrono::Duration::seconds(60));
        let json = serde_json::to_string(&t).unwrap();
        let t2: Task = serde_json::from_str(&json).unwrap();
        assert!(t2.retry_after.is_some());
        // Should be within 1 second of the original
        let diff = (t.retry_after.unwrap() - t2.retry_after.unwrap())
            .num_milliseconds()
            .abs();
        assert!(diff < 1000, "retry_after roundtrip drift: {diff}ms");
    }
}
