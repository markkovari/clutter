//! Contract tests: verify JSON shapes of Rust types match what the TypeScript
//! frontend expects.  If a field is renamed or removed these tests break before
//! the dashboard silently shows `undefined`.

use chrono::Utc;
use serde_json::Value;

use clutter_control_plane::broadcast::WsEvent;
use clutter_control_plane::events::{EventStatus, PipelineEvent};
use clutter_control_plane::tasks::{Project, Task, TaskStatus};

// ── helpers ──────────────────────────────────────────────────────────────────

fn json_keys(v: &Value) -> Vec<String> {
    v.as_object()
        .expect("expected JSON object")
        .keys()
        .cloned()
        .collect()
}

fn assert_has_key(v: &Value, key: &str) {
    assert!(
        v.as_object()
            .expect("expected JSON object")
            .contains_key(key),
        "missing expected key: {key}"
    );
}

// ── 1. Task ──────────────────────────────────────────────────────────────────

#[test]
fn test_task_json_has_expected_fields() {
    let mut task = Task::new("implement login feature");
    task.id = Some("task-001".into());
    task.repo_url = Some("https://github.com/org/repo".into());
    task.project_id = Some("proj-001".into());
    task.status = TaskStatus::InProgress;
    task.claimed_by = Some("agent-a".into());
    task.result = Some("success".into());
    task.branch_name = Some("feat/login".into());
    task.pr_url = Some("https://github.com/org/repo/pull/1".into());
    task.attempts = 2;
    task.max_attempts = 3;
    task.max_turns = 30;
    task.duration_secs = 120;

    let v: Value = serde_json::to_value(&task).unwrap();

    let expected = [
        "id",
        "description",
        "repo_url",
        "project_id",
        "status",
        "claimed_by",
        "result",
        "branch_name",
        "pr_url",
        "attempts",
        "max_attempts",
        "max_turns",
        "duration_secs",
        "created_at",
        "updated_at",
    ];

    for key in &expected {
        assert_has_key(&v, key);
    }
}

// ── 2. Project ───────────────────────────────────────────────────────────────

#[test]
fn test_project_json_has_expected_fields() {
    let mut project = Project::new("my-project", "https://github.com/org/repo");
    project.id = Some("proj-001".into());
    project.description = Some("A test project".into());

    let v: Value = serde_json::to_value(&project).unwrap();

    let expected = [
        "id",
        "name",
        "repo_url",
        "description",
        "created_at",
        "updated_at",
    ];

    for key in &expected {
        assert_has_key(&v, key);
    }
}

// ── 3. WsEvent::TaskUpdate ──────────────────────────────────────────────────

#[test]
fn test_ws_event_task_update_shape() {
    let event = WsEvent::TaskUpdate {
        task_id: "task-001".into(),
        status: "done".into(),
        pr_url: Some("https://github.com/org/repo/pull/42".into()),
        branch_name: Some("feat/awesome".into()),
    };

    let v: Value = serde_json::to_value(&event).unwrap();

    assert_eq!(v["type"], "task_update", "tagged enum discriminator must be 'task_update'");
    assert_has_key(&v, "task_id");
    assert_has_key(&v, "status");
}

// ── 4. WsEvent::AgentStatus ────────────────────────────────────────────────

#[test]
fn test_ws_event_agent_status_shape() {
    let event = WsEvent::AgentStatus {
        agent_id: "agent-a".into(),
        status: "running".into(),
        iteration: 5,
        current_step: Some("cloning".into()),
    };

    let v: Value = serde_json::to_value(&event).unwrap();

    assert_eq!(
        v["type"], "agent_status",
        "tagged enum discriminator must be 'agent_status'"
    );
    assert_has_key(&v, "agent_id");
    assert_has_key(&v, "status");
    assert_has_key(&v, "iteration");
}

// ── 5. PipelineEvent ────────────────────────────────────────────────────────

#[test]
fn test_pipeline_event_json_has_expected_fields() {
    let event = PipelineEvent {
        agent_id: "agent-b".into(),
        task_id: "task-002".into(),
        stage: "build".into(),
        status: EventStatus::Started,
        error: Some("compile error".into()),
        timestamp: Utc::now(),
    };

    let v: Value = serde_json::to_value(&event).unwrap();

    let expected = [
        "agent_id",
        "task_id",
        "stage",
        "status",
        "error",
        "timestamp",
    ];

    for key in &expected {
        assert_has_key(&v, key);
    }
}

// ── 6. TaskStatus snake_case ────────────────────────────────────────────────

#[test]
fn test_task_status_serializes_as_snake_case() {
    let v: Value = serde_json::to_value(&TaskStatus::InProgress).unwrap();
    assert_eq!(
        v.as_str().unwrap(),
        "in_progress",
        "TaskStatus::InProgress must serialize as \"in_progress\", not \"InProgress\""
    );

    // Verify all variants while we are here.
    assert_eq!(serde_json::to_value(&TaskStatus::Open).unwrap(), "open");
    assert_eq!(serde_json::to_value(&TaskStatus::Claimed).unwrap(), "claimed");
    assert_eq!(serde_json::to_value(&TaskStatus::Done).unwrap(), "done");
    assert_eq!(serde_json::to_value(&TaskStatus::Failed).unwrap(), "failed");
}
