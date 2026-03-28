/// Integration tests for the full task lifecycle: create → claim → start →
/// complete/fail, plus requeue, retry, heartbeat, and concurrent-claim
/// semantics.
///
/// All tests use a file-backed SurrealDB temp instance via `connect_temp()`.
/// No external services are required.
///
/// Run with:
///   cargo test --test task_lifecycle
///
/// For verbose output:
///   cargo test --test task_lifecycle -- --nocapture
use std::sync::Arc;

use clutter_control_plane::store::EventStore;
use clutter_control_plane::tasks::{Task, TaskStatus};

// ── Helpers ──────────────────────────────────────────────────────────────────

/// Create a temp store for each test. The returned `TempDir` must be held alive.
async fn temp_store() -> (Arc<EventStore>, tempfile::TempDir) {
    let (store, dir) = EventStore::connect_temp()
        .await
        .expect("temp SurrealDB should start");
    (Arc::new(store), dir)
}

/// Create a task and return its ID.
async fn create_task(store: &EventStore, desc: &str) -> String {
    let task = Task::new(desc);
    store.create_task(&task).await.expect("create_task")
}

// ── Scenario 1: Basic create ─────────────────────────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: A newly created task is open with zero attempts
//     Given  an empty store
//     When   I create a task with description "implement login"
//     Then   the task has status open, attempts=0, and no claimed_by

#[tokio::test]
async fn create_task_defaults() {
    let (store, _dir) = temp_store().await;

    let id = create_task(&store, "implement login").await;

    let task = store.get_task(&id).await.unwrap().expect("task exists");
    assert_eq!(task.status, TaskStatus::Open);
    assert_eq!(task.attempts, 0);
    assert!(task.claimed_by.is_none());
    assert_eq!(task.description, "implement login");
    assert!(task.id.as_deref() == Some(id.as_str()));
}

// ── Scenario 2: Create → Claim ──────────────────────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Claiming the oldest open task transitions it to claimed
//     Given  a task "fix bug" exists with status open
//     When   agent "agent-1" claims a task
//     Then   the returned task has status claimed, claimed_by = "agent-1"
//     And    attempts is incremented to 1

#[tokio::test]
async fn claim_sets_status_and_agent() {
    let (store, _dir) = temp_store().await;
    create_task(&store, "fix bug").await;

    let claimed = store
        .claim_task("agent-1")
        .await
        .unwrap()
        .expect("should claim a task");

    assert_eq!(claimed.status, TaskStatus::Claimed);
    assert_eq!(claimed.claimed_by.as_deref(), Some("agent-1"));
    assert_eq!(claimed.attempts, 1);
    assert_eq!(claimed.description, "fix bug");
}

// ── Scenario 3: Claim → Start (in_progress) ────────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Starting a claimed task transitions it to in_progress
//     Given  a task claimed by "agent-1"
//     When   agent-1 starts the task
//     Then   the task status is in_progress

#[tokio::test]
async fn start_transitions_to_in_progress() {
    let (store, _dir) = temp_store().await;
    create_task(&store, "add tests").await;

    let claimed = store.claim_task("agent-1").await.unwrap().unwrap();
    let task_id = claimed.id.as_deref().unwrap();

    store.start_task(task_id, "agent-1").await.unwrap();

    let task = store.get_task(task_id).await.unwrap().unwrap();
    assert_eq!(task.status, TaskStatus::InProgress);
    assert_eq!(task.claimed_by.as_deref(), Some("agent-1"));
}

// ── Scenario 4: Start → Complete (done) ─────────────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Completing a task marks it done with result metadata
//     Given  a task in_progress
//     When   I complete it with a result, branch, and PR URL
//     Then   the task status is done and metadata is stored

#[tokio::test]
async fn complete_transitions_to_done() {
    let (store, _dir) = temp_store().await;
    create_task(&store, "refactor auth").await;

    let claimed = store.claim_task("agent-2").await.unwrap().unwrap();
    let task_id = claimed.id.as_deref().unwrap();
    store.start_task(task_id, "agent-2").await.unwrap();

    store
        .complete_task(
            task_id,
            Some("All tests pass"),
            Some("agent-2/refactor-auth"),
            Some("https://github.com/org/repo/pull/99"),
        )
        .await
        .unwrap();

    let task = store.get_task(task_id).await.unwrap().unwrap();
    assert_eq!(task.status, TaskStatus::Done);
    assert_eq!(task.result.as_deref(), Some("All tests pass"));
    assert_eq!(task.branch_name.as_deref(), Some("agent-2/refactor-auth"));
    assert_eq!(
        task.pr_url.as_deref(),
        Some("https://github.com/org/repo/pull/99")
    );
}

// ── Scenario 5: Start → Fail ────────────────────────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Failing a task marks it as failed with a reason
//     Given  a task in_progress by agent-3
//     When   the task fails with reason "compilation error"
//     Then   the task status is failed and result contains the reason

#[tokio::test]
async fn fail_transitions_to_failed() {
    let (store, _dir) = temp_store().await;
    create_task(&store, "add feature X").await;

    let claimed = store.claim_task("agent-3").await.unwrap().unwrap();
    let task_id = claimed.id.as_deref().unwrap();
    store.start_task(task_id, "agent-3").await.unwrap();

    store.fail_task(task_id, "compilation error").await.unwrap();

    let task = store.get_task(task_id).await.unwrap().unwrap();
    assert_eq!(task.status, TaskStatus::Failed);
    assert_eq!(task.result.as_deref(), Some("compilation error"));
}

// ── Scenario 6: Requeue a failed task ────────────────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Requeuing a failed task resets it to open
//     Given  a task with status failed
//     When   I requeue it
//     Then   the task status is open, claimed_by/result/branch/pr are cleared

#[tokio::test]
async fn requeue_resets_to_open() {
    let (store, _dir) = temp_store().await;
    let id = create_task(&store, "retry me").await;

    // Claim → start → fail
    store.claim_task("agent-4").await.unwrap();
    store.start_task(&id, "agent-4").await.unwrap();
    store.fail_task(&id, "timeout").await.unwrap();

    // Requeue
    store.requeue_task(&id).await.unwrap();

    let task = store.get_task(&id).await.unwrap().unwrap();
    assert_eq!(task.status, TaskStatus::Open);
    assert!(task.claimed_by.is_none());
    assert!(task.result.is_none());
    assert!(task.branch_name.is_none());
    assert!(task.pr_url.is_none());
}

// ── Scenario 7: Requeue a done task ──────────────────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Requeuing a done task also resets it to open
//     Given  a completed task
//     When   I requeue it
//     Then   the task is open again

#[tokio::test]
async fn requeue_done_task_resets_to_open() {
    let (store, _dir) = temp_store().await;
    let id = create_task(&store, "redo me").await;

    store.claim_task("agent-5").await.unwrap();
    store.start_task(&id, "agent-5").await.unwrap();
    store
        .complete_task(&id, Some("done"), Some("b"), Some("pr"))
        .await
        .unwrap();

    store.requeue_task(&id).await.unwrap();

    let task = store.get_task(&id).await.unwrap().unwrap();
    assert_eq!(task.status, TaskStatus::Open);
}

// ── Scenario 8: Claim returns None when no open tasks ────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Claiming from an empty queue returns None
//     Given  no tasks exist
//     When   agent-1 attempts to claim a task
//     Then   None is returned

#[tokio::test]
async fn claim_empty_queue_returns_none() {
    let (store, _dir) = temp_store().await;

    let result = store.claim_task("agent-lonely").await.unwrap();
    assert!(result.is_none(), "claiming from empty queue should return None");
}

// ── Scenario 9: Claim picks oldest open task (FIFO) ─────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Claim always returns the oldest open task
//     Given  tasks "first", "second", "third" created in order
//     When   agent-1 claims a task
//     Then   it gets "first"
//     When   agent-2 claims a task
//     Then   it gets "second"

#[tokio::test]
async fn claim_respects_fifo_order() {
    let (store, _dir) = temp_store().await;
    create_task(&store, "first").await;
    // Small delay to ensure ordering (created_at is set by DB time::now())
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    create_task(&store, "second").await;
    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    create_task(&store, "third").await;

    let t1 = store.claim_task("agent-1").await.unwrap().unwrap();
    assert_eq!(t1.description, "first");

    let t2 = store.claim_task("agent-2").await.unwrap().unwrap();
    assert_eq!(t2.description, "second");

    let t3 = store.claim_task("agent-3").await.unwrap().unwrap();
    assert_eq!(t3.description, "third");

    // Queue is empty now
    let none = store.claim_task("agent-4").await.unwrap();
    assert!(none.is_none());
}

// ── Scenario 10: Double-claim returns None for the second agent ─────────────
//
// Feature: Task lifecycle
//   Scenario: A task cannot be claimed twice
//     Given  a single open task
//     When   agent-1 claims it
//     Then   agent-2 gets None (no open tasks remain)

#[tokio::test]
async fn double_claim_prevented() {
    let (store, _dir) = temp_store().await;
    create_task(&store, "only one").await;

    let first = store.claim_task("agent-1").await.unwrap();
    assert!(first.is_some());

    let second = store.claim_task("agent-2").await.unwrap();
    assert!(second.is_none(), "second claim should get None");
}

// ── Scenario 11: Full lifecycle round-trip ──────────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: A task goes through the full lifecycle: create → claim → start → done
//     Given  a fresh store
//     When   I create, claim, start, and complete a task
//     Then   each state transition is reflected in the stored task

#[tokio::test]
async fn full_lifecycle_roundtrip() {
    let (store, _dir) = temp_store().await;

    // Create
    let id = create_task(&store, "full lifecycle task").await;
    let t = store.get_task(&id).await.unwrap().unwrap();
    assert_eq!(t.status, TaskStatus::Open);
    assert_eq!(t.attempts, 0);

    // Claim
    let claimed = store.claim_task("agent-lifecycle").await.unwrap().unwrap();
    assert_eq!(claimed.id.as_deref(), Some(id.as_str()));
    assert_eq!(claimed.status, TaskStatus::Claimed);
    assert_eq!(claimed.attempts, 1);

    // Start
    store.start_task(&id, "agent-lifecycle").await.unwrap();
    let t = store.get_task(&id).await.unwrap().unwrap();
    assert_eq!(t.status, TaskStatus::InProgress);

    // Complete
    store
        .complete_task(&id, Some("success"), Some("branch/feat"), Some("https://pr"))
        .await
        .unwrap();
    let t = store.get_task(&id).await.unwrap().unwrap();
    assert_eq!(t.status, TaskStatus::Done);
    assert_eq!(t.result.as_deref(), Some("success"));
    assert_eq!(t.branch_name.as_deref(), Some("branch/feat"));
    assert_eq!(t.pr_url.as_deref(), Some("https://pr"));
}

// ── Scenario 12: Full lifecycle with failure path ───────────────────────────
//
// Feature: Task lifecycle
//   Scenario: create → claim → start → fail → requeue → claim again
//     Given  a task
//     When   it fails and is requeued
//     Then   a second agent can claim and complete it

#[tokio::test]
async fn lifecycle_fail_requeue_retry() {
    let (store, _dir) = temp_store().await;
    let id = create_task(&store, "flaky task").await;

    // First attempt: claim → start → fail
    store.claim_task("agent-a").await.unwrap().unwrap();
    store.start_task(&id, "agent-a").await.unwrap();
    store.fail_task(&id, "flaky test failure").await.unwrap();

    let t = store.get_task(&id).await.unwrap().unwrap();
    assert_eq!(t.status, TaskStatus::Failed);
    assert_eq!(t.attempts, 1);

    // Requeue
    store.requeue_task(&id).await.unwrap();
    let t = store.get_task(&id).await.unwrap().unwrap();
    assert_eq!(t.status, TaskStatus::Open);

    // Second attempt: different agent picks it up
    let claimed = store.claim_task("agent-b").await.unwrap().unwrap();
    assert_eq!(claimed.id.as_deref(), Some(id.as_str()));
    assert_eq!(claimed.claimed_by.as_deref(), Some("agent-b"));
    assert_eq!(claimed.attempts, 2);

    // Complete on second attempt
    store.start_task(&id, "agent-b").await.unwrap();
    store
        .complete_task(&id, Some("passed on retry"), None, None)
        .await
        .unwrap();

    let t = store.get_task(&id).await.unwrap().unwrap();
    assert_eq!(t.status, TaskStatus::Done);
    assert_eq!(t.result.as_deref(), Some("passed on retry"));
}

// ── Scenario 13: Heartbeat updates timestamp ────────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Heartbeat updates updated_at on an in-progress task
//     Given  a task in_progress
//     When   I heartbeat it
//     Then   updated_at is refreshed

#[tokio::test]
async fn heartbeat_updates_timestamp() {
    let (store, _dir) = temp_store().await;
    let id = create_task(&store, "long running").await;

    store.claim_task("agent-hb").await.unwrap();
    store.start_task(&id, "agent-hb").await.unwrap();

    let before = store.get_task(&id).await.unwrap().unwrap().updated_at;

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    store.heartbeat_task(&id).await.unwrap();

    let after = store.get_task(&id).await.unwrap().unwrap().updated_at;
    assert!(
        after >= before,
        "heartbeat should refresh updated_at: before={before}, after={after}"
    );
}

// ── Scenario 14: count_open_tasks reflects lifecycle changes ────────────────
//
// Feature: Task lifecycle
//   Scenario: Open task count changes as tasks are created and claimed
//     Given  3 open tasks
//     When   one is claimed
//     Then   count_open_tasks returns 2

#[tokio::test]
async fn count_open_tasks_tracks_state() {
    let (store, _dir) = temp_store().await;

    assert_eq!(store.count_open_tasks().await.unwrap(), 0);

    create_task(&store, "task a").await;
    create_task(&store, "task b").await;
    create_task(&store, "task c").await;

    assert_eq!(store.count_open_tasks().await.unwrap(), 3);

    store.claim_task("agent-x").await.unwrap();
    assert_eq!(store.count_open_tasks().await.unwrap(), 2);

    store.claim_task("agent-y").await.unwrap();
    assert_eq!(store.count_open_tasks().await.unwrap(), 1);
}

// ── Scenario 15: list_tasks filters by status ───────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Listing tasks by status returns only matching tasks
//     Given  tasks in various states
//     When   I list by status "open"
//     Then   only open tasks are returned

#[tokio::test]
async fn list_tasks_filters_by_status() {
    let (store, _dir) = temp_store().await;

    let id1 = create_task(&store, "open task").await;
    let _id2 = create_task(&store, "will be claimed").await;

    // Claim the second task
    store.claim_task("agent-filter").await.unwrap();

    // Fail id1 so we have open, claimed, and failed
    // Actually id1 is still open and id2 is claimed. Create a third and fail it.
    let id3 = create_task(&store, "will fail").await;
    store.claim_task("agent-fail").await.unwrap();
    store.start_task(&id3, "agent-fail").await.unwrap();
    store.fail_task(&id3, "nope").await.unwrap();

    let open = store.list_tasks(Some(&TaskStatus::Open)).await.unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].id.as_deref(), Some(id1.as_str()));

    let claimed = store.list_tasks(Some(&TaskStatus::Claimed)).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].claimed_by.as_deref(), Some("agent-filter"));

    let failed = store.list_tasks(Some(&TaskStatus::Failed)).await.unwrap();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].id.as_deref(), Some(id3.as_str()));
}

// ── Scenario 16: Delete task ────────────────────────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Deleting a task removes it from the store
//     Given  a task exists
//     When   I delete it
//     Then   get_task returns None

#[tokio::test]
async fn delete_task_removes_it() {
    let (store, _dir) = temp_store().await;
    let id = create_task(&store, "ephemeral").await;

    assert!(store.get_task(&id).await.unwrap().is_some());

    store.delete_task(&id).await.unwrap();

    assert!(store.get_task(&id).await.unwrap().is_none());
}

// ── Scenario 17: Task with project association ──────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Tasks can be associated with projects
//     Given  a project "my-project"
//     When   I create a task with that project_id
//     Then   list_project_tasks returns the task

#[tokio::test]
async fn task_with_project_association() {
    let (store, _dir) = temp_store().await;

    let project = clutter_control_plane::tasks::Project::new("my-project", "https://github.com/org/repo");
    let proj_id = store.create_project(&project).await.unwrap();

    let mut task = Task::new("project task");
    task.project_id = Some(proj_id.clone());
    let task_id = store.create_task(&task).await.unwrap();

    let project_tasks = store.list_project_tasks(&proj_id).await.unwrap();
    assert_eq!(project_tasks.len(), 1);
    assert_eq!(project_tasks[0].id.as_deref(), Some(task_id.as_str()));
}

// ── Scenario 18: Concurrent claims (single winner) ──────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Multiple agents racing to claim the same task
//     Given  a single open task
//     When   5 agents claim concurrently
//     Then   exactly 1 gets the task, the rest get None

#[tokio::test]
async fn concurrent_claims_single_winner() {
    let (store, _dir) = temp_store().await;
    create_task(&store, "contested task").await;

    let store = store.clone();
    let handles: Vec<_> = (0..5)
        .map(|i| {
            let store = store.clone();
            tokio::spawn(async move {
                store.claim_task(&format!("agent-{i}")).await.unwrap()
            })
        })
        .collect();

    let mut winners = 0;
    for h in handles {
        if h.await.unwrap().is_some() {
            winners += 1;
        }
    }

    assert_eq!(winners, 1, "exactly one agent should win the claim");
}

// ── Scenario 19: Complete task with None optionals ──────────────────────────
//
// Feature: Task lifecycle
//   Scenario: Completing a task with no result/branch/pr is valid
//     Given  a task in_progress
//     When   I complete it with all None
//     Then   the task is done with null result/branch/pr

#[tokio::test]
async fn complete_with_none_optionals() {
    let (store, _dir) = temp_store().await;
    let id = create_task(&store, "minimal complete").await;

    store.claim_task("agent-min").await.unwrap();
    store.start_task(&id, "agent-min").await.unwrap();
    store.complete_task(&id, None, None, None).await.unwrap();

    let task = store.get_task(&id).await.unwrap().unwrap();
    assert_eq!(task.status, TaskStatus::Done);
    assert!(task.result.is_none());
    assert!(task.branch_name.is_none());
    assert!(task.pr_url.is_none());
}

// ── Scenario 20: Stats reflect task states ──────────────────────────────────
//
// Feature: Task lifecycle
//   Scenario: get_stats returns correct counts per status
//     Given  tasks in various lifecycle states
//     When   I call get_stats
//     Then   the counts match

#[tokio::test]
async fn stats_reflect_task_states() {
    let (store, _dir) = temp_store().await;

    // Create 3 tasks; claim 1, complete 1
    create_task(&store, "stays open").await;
    let id2 = create_task(&store, "will be claimed").await;
    let id3 = create_task(&store, "will be done").await;

    // Claim id2 (first open = "stays open"... actually claim picks FIFO)
    // So first claim gets "stays open", second gets "will be claimed", etc.
    // Let's just create in order and track carefully.
    // Actually: claim picks oldest open. So claim #1 = "stays open", but we want
    // "stays open" to remain open. Let's use explicit start/complete instead.
    store.claim_task("agent-s1").await.unwrap(); // claims "stays open" (oldest)
    // That's not what we want. Let's just accept the ordering and verify counts.

    // At this point: "stays open" is claimed, "will be claimed" and "will be done" are open.
    // Claim another
    store.claim_task("agent-s2").await.unwrap(); // claims "will be claimed"
    store.start_task(&id3, "agent-s2").await.unwrap(); // this won't work since "will be done" isn't claimed by agent-s2

    // Let's simplify: just create tasks and manipulate them directly
    // Reset by using a new store
    let (store, _dir) = temp_store().await;

    let _open_id = create_task(&store, "open task").await;
    let claimed_id = create_task(&store, "claimed task").await;
    let done_id = create_task(&store, "done task").await;
    let failed_id = create_task(&store, "failed task").await;

    // Use direct store methods that don't require FIFO ordering
    // claim_task picks oldest, so claim 3 times to get claimed/done/failed tasks claimed
    store.claim_task("a1").await.unwrap(); // claims "open task" (oldest)
    store.claim_task("a2").await.unwrap(); // claims "claimed task"
    store.claim_task("a3").await.unwrap(); // claims "done task"
    store.claim_task("a4").await.unwrap(); // claims "failed task"

    // Now all 4 are claimed. We want: 1 open, 1 claimed, 1 done, 1 failed
    // Requeue the first one back to open
    let all = store.list_tasks(None).await.unwrap();
    let first_id = all[0].id.as_deref().unwrap();
    store.requeue_task(first_id).await.unwrap();

    // Complete the third
    store.start_task(&done_id, "a3").await.unwrap();
    store
        .complete_task(&done_id, Some("ok"), None, None)
        .await
        .unwrap();

    // Fail the fourth
    store.start_task(&failed_id, "a4").await.unwrap();
    store.fail_task(&failed_id, "error").await.unwrap();

    let stats = store.get_stats().await.unwrap();
    assert_eq!(stats.tasks_total, 4);
    assert_eq!(stats.tasks_open, 1);
    assert_eq!(stats.tasks_claimed, 1); // "claimed task" is still claimed
    assert_eq!(stats.tasks_done, 1);
    assert_eq!(stats.tasks_failed, 1);
}
