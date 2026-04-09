/// Smoke / integration tests for the control-plane task lifecycle.
///
/// These tests exercise the full happy-path and failure-path flows without
/// starting Docker containers — only an in-memory SurrealDB instance and the
/// Axum HTTP router (via `tower::ServiceExt`, no TCP listener needed).
///
/// Run with:
///   cargo test -p clutter-control-plane smoke
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::Value;
use tokio::net::TcpListener;

use clutter_control_plane::alerting::AlertEngine;
use clutter_control_plane::broadcast::new_broadcaster;
use clutter_control_plane::dashboard;
use clutter_control_plane::resources::ResourceMonitor;
use clutter_control_plane::store::EventStore;

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Spin up control plane on a random port; return (base_url, store, _dir).
/// The returned `tempfile::TempDir` must be kept alive for the duration of the test.
async fn start_server() -> (String, Arc<EventStore>, tempfile::TempDir) {
    let (store, dir) = EventStore::connect_temp()
        .await
        .expect("persistent SurrealDB");
    let store = Arc::new(store);
    let broadcaster = new_broadcaster();
    let resource_monitor = ResourceMonitor::new();
    let alert_engine = AlertEngine::new(store.clone(), resource_monitor.clone(), None);

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind port");
    let port = listener.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");

    let router = dashboard::build_router_full(
        store.clone(),
        broadcaster,
        None,
        Some(resource_monitor),
        "docker".into(),
        Some(alert_engine),
    );

    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });

    // Give server a moment to accept connections
    tokio::time::sleep(Duration::from_millis(20)).await;

    (base, store, dir)
}

/// POST JSON to `url`, return parsed response body.
async fn post_json(url: &str, body: Value) -> (StatusCode, Value) {
    let client = reqwest::Client::new();
    let resp = client
        .post(url)
        .json(&body)
        .send()
        .await
        .expect("POST request");
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap();
    let json: Value = resp.json().await.unwrap_or(Value::Null);
    (status, json)
}

/// GET JSON from `url`.
async fn get_json(url: &str) -> (StatusCode, Value) {
    let resp = reqwest::get(url).await.expect("GET request");
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap();
    let json: Value = resp.json().await.unwrap_or(Value::Null);
    (status, json)
}

/// GET raw text from `url`.
async fn get_text(url: &str) -> (StatusCode, String) {
    let resp = reqwest::get(url).await.expect("GET request");
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap();
    let text = resp.text().await.unwrap_or_default();
    (status, text)
}

// ── Test 1: Full task lifecycle (happy path) ─────────────────────────────────

#[tokio::test]
async fn test_full_task_lifecycle() {
    let (base, store, _dir) = start_server().await;

    // 1. Create a project
    let (status, body) = post_json(
        &format!("{base}/api/projects"),
        serde_json::json!({
            "name": "lifecycle-project",
            "repo_url": "https://github.com/org/repo"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "project create should return 200");
    let project_id = body["id"]
        .as_str()
        .expect("project should have id")
        .to_string();
    assert!(!project_id.is_empty());

    // 2. Create a task in that project
    let (status, body) = post_json(
        &format!("{base}/api/projects/{project_id}/tasks"),
        serde_json::json!({ "description": "implement feature Z" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "task create should return 200");
    let task_id = body["id"]
        .as_str()
        .expect("task should have id")
        .to_string();
    assert!(!task_id.is_empty());

    // 3. Verify task appears in GET /api/tasks with status "open"
    let (status, tasks) = get_json(&format!("{base}/api/tasks")).await;
    assert_eq!(status, StatusCode::OK);
    let arr = tasks.as_array().expect("tasks should be an array");
    let found = arr
        .iter()
        .find(|t| t["id"] == task_id)
        .expect("created task should appear in the list");
    assert_eq!(found["status"], "open");

    // 4. Simulate agent claiming via store
    let claimed = store
        .claim_task("test-agent")
        .await
        .expect("claim_task should succeed");
    assert!(claimed.is_some(), "claim should return a task");

    // 5. Verify task status is "claimed"
    let (status, task_json) = get_json(&format!("{base}/api/tasks/{task_id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(task_json["status"], "claimed");

    // 6. Simulate agent completing
    store
        .complete_task(&task_id, Some("done"), Some("test-agent/fix-bug"), None)
        .await
        .expect("complete_task should succeed");

    // 7. Verify task status is "done" via GET /api/tasks/{id}
    let (status, task_json) = get_json(&format!("{base}/api/tasks/{task_id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(task_json["status"], "done");
    assert_eq!(task_json["result"], "done");
    assert_eq!(task_json["branch_name"], "test-agent/fix-bug");

    // 8. Verify GET /api/stats shows updated counts
    let (status, stats) = get_json(&format!("{base}/api/stats")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stats["tasks_done"], 1, "stats should show 1 done task");

    // 9. Verify GET /api/projects/{id}/stats reflects the completed task
    let (status, pstats) = get_json(&format!("{base}/api/projects/{project_id}/stats")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        pstats["tasks_done"], 1,
        "project stats should show 1 done task"
    );
}

// ── Test 2: Task failure and retry ───────────────────────────────────────────

#[tokio::test]
async fn test_task_failure_and_retry() {
    let (base, store, _dir) = start_server().await;

    // Create a task with max_attempts=3
    let (status, body) = post_json(
        &format!("{base}/api/tasks"),
        serde_json::json!({
            "description": "flaky task that fails first try"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let task_id = body["id"]
        .as_str()
        .expect("task should have id")
        .to_string();

    // Claim it
    let claimed = store
        .claim_task("retry-agent")
        .await
        .expect("claim should succeed");
    assert!(claimed.is_some());

    // Fail it
    store
        .fail_task(&task_id, "transient error")
        .await
        .expect("fail_task should succeed");

    // Verify status is "failed"
    let (status, task_json) = get_json(&format!("{base}/api/tasks/{task_id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(task_json["status"], "failed");

    // Requeue it
    store
        .requeue_task(&task_id)
        .await
        .expect("requeue_task should succeed");

    // Verify status is "open" again
    let (status, task_json) = get_json(&format!("{base}/api/tasks/{task_id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(task_json["status"], "open");

    // Claim and complete on second try
    let claimed = store
        .claim_task("retry-agent")
        .await
        .expect("second claim should succeed");
    assert!(claimed.is_some());
    store
        .complete_task(&task_id, Some("success on retry"), None, None)
        .await
        .expect("complete should succeed");

    // Verify final status is "done"
    let (status, task_json) = get_json(&format!("{base}/api/tasks/{task_id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(task_json["status"], "done");
    assert_eq!(task_json["result"], "success on retry");
}

// ── Test 3: Alerts endpoint returns empty ────────────────────────────────────

#[tokio::test]
async fn test_alerts_endpoint_returns_empty() {
    let (base, _, _dir) = start_server().await;

    let (status, body) = get_json(&format!("{base}/api/alerts")).await;
    assert_eq!(status, StatusCode::OK);
    let arr = body.as_array().expect("alerts should be an array");
    assert!(arr.is_empty(), "no alerts should have fired");
}

// ── Test 4: Costs endpoint ───────────────────────────────────────────────────

#[tokio::test]
async fn test_costs_endpoint() {
    let (base, store, _dir) = start_server().await;

    // Create a project
    let (status, body) = post_json(
        &format!("{base}/api/projects"),
        serde_json::json!({
            "name": "cost-project",
            "repo_url": "https://github.com/org/cost-repo"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let project_id = body["id"]
        .as_str()
        .expect("project should have id")
        .to_string();

    // Create a task in that project
    let (status, body) = post_json(
        &format!("{base}/api/projects/{project_id}/tasks"),
        serde_json::json!({ "description": "expensive task" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let task_id = body["id"]
        .as_str()
        .expect("task should have id")
        .to_string();

    // Claim and complete, then set duration
    store.claim_task("cost-agent").await.expect("claim");
    store
        .complete_task(&task_id, Some("done"), None, None)
        .await
        .expect("complete");
    store
        .set_task_duration(&task_id, 3600)
        .await
        .expect("set duration");

    // Verify /api/costs returns non-zero estimated cost
    let (status, costs) = get_json(&format!("{base}/api/costs")).await;
    assert_eq!(status, StatusCode::OK);
    let total_cost = costs["total_estimated_cost_usd"]
        .as_f64()
        .expect("should have total_estimated_cost_usd");
    assert!(
        total_cost > 0.0,
        "cost should be > 0 after a task with duration"
    );
    let total_secs = costs["total_compute_secs"]
        .as_u64()
        .expect("should have total_compute_secs");
    assert_eq!(total_secs, 3600);
}

// ── Test 5: Prometheus metrics endpoint ──────────────────────────────────────

#[tokio::test]
async fn test_prometheus_metrics_endpoint() {
    let (base, _, _dir) = start_server().await;

    let (status, body) = get_text(&format!("{base}/metrics")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("clutter_tasks_total"),
        "metrics body should contain clutter_tasks_total"
    );
}
