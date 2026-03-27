/// E2E integration tests for the Clutter control plane.
///
/// All tests spin up a real in-memory SurrealDB instance and a real Axum
/// HTTP server on a random OS-assigned port. No external services (NATS,
/// Kubernetes, Docker) are required — those paths are tested via unit tests
/// or skipped when the service is unavailable.
///
/// Run with:
///   cargo test --test e2e
///
/// For verbose output:
///   cargo test --test e2e -- --nocapture
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use futures_util::StreamExt;
use serde_json::Value;
use tokio::net::TcpListener;
use tokio_tungstenite::{connect_async, tungstenite::Message};

// Re-export from the binary crate so we can use internal types
// (integration tests run in a separate crate but share the same source)
use clutter_control_plane::broadcast::new_broadcaster;
use clutter_control_plane::dashboard;
use clutter_control_plane::store::EventStore;

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Spin up control plane on a random port; return (base_url, port).
async fn start_server() -> (String, u16) {
    let store = Arc::new(
        EventStore::connect_memory()
            .await
            .expect("in-memory SurrealDB"),
    );
    let broadcaster = new_broadcaster();

    // Bind to port 0 to get a random available port
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind port");
    let port = listener.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");

    tokio::spawn(async move {
        axum::serve(
            listener,
            dashboard::build_router(store, broadcaster),
        )
        .await
        .unwrap();
    });

    // Give server a moment to accept
    tokio::time::sleep(Duration::from_millis(20)).await;

    (base, port)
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

// ── Scenario 1: Health check ──────────────────────────────────────────────────

#[tokio::test]
async fn scenario_health_check() {
    let (base, _) = start_server().await;
    let (status, body) = get_json(&format!("{base}/api/health")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
}

// ── Scenario 2: Task lifecycle (create → list → seen in queue) ────────────────

#[tokio::test]
async fn scenario_task_lifecycle() {
    let (base, _) = start_server().await;

    // Create a task
    let (status, body) = post_json(
        &format!("{base}/api/tasks"),
        serde_json::json!({ "description": "implement feature X" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "task create should return 200");
    let task_id = body["id"].as_str().expect("response should have id").to_string();
    assert!(!task_id.is_empty());

    // List tasks — should contain our task
    let (status, tasks) = get_json(&format!("{base}/api/tasks")).await;
    assert_eq!(status, StatusCode::OK);
    let arr = tasks.as_array().expect("tasks should be an array");
    assert!(!arr.is_empty(), "task list should not be empty");

    let found = arr.iter().any(|t| {
        t["description"] == "implement feature X" && t["status"] == "open"
    });
    assert!(found, "created task should appear in the list as open");
}

// ── Scenario 3: Multiple tasks, PATCH completes a task ───────────────────────

#[tokio::test]
async fn scenario_patch_task_done() {
    let (base, _) = start_server().await;

    // Create
    let (_, body) = post_json(
        &format!("{base}/api/tasks"),
        serde_json::json!({ "description": "add pagination" }),
    )
    .await;
    let id = body["id"].as_str().unwrap().to_string();

    // PATCH with branch + PR URL
    let client = reqwest::Client::new();
    let resp = client
        .patch(&format!("{base}/api/tasks/{id}"))
        .json(&serde_json::json!({
            "pr_url": "https://github.com/org/repo/pull/42",
            "branch_name": "agent-1/add-pagination"
        }))
        .send()
        .await
        .expect("PATCH request");
    assert_eq!(resp.status().as_u16(), 200);

    // List — task should now be "done" with PR url
    let (_, tasks) = get_json(&format!("{base}/api/tasks")).await;
    let arr = tasks.as_array().unwrap();
    let t = arr.iter().find(|t| t["id"] == id).expect("task should still exist");
    assert_eq!(t["status"], "done");
    assert_eq!(t["pr_url"], "https://github.com/org/repo/pull/42");
    assert_eq!(t["branch_name"], "agent-1/add-pagination");
}

// ── Scenario 4: Knowledge store + search ─────────────────────────────────────

#[tokio::test]
async fn scenario_knowledge_search() {
    let (base, _) = start_server().await;

    // Ingest a conversation turn (which gets stored in knowledge via /api/conversation)
    let (status, _) = post_json(
        &format!("{base}/api/conversation"),
        serde_json::json!({
            "agent_id": "agent-1",
            "task_id": "task-42",
            "role": "assistant",
            "content": "The authentication bug was caused by a missing CSRF token in the middleware.",
            "timestamp": "2026-03-27T10:00:00Z"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    // Search knowledge for "CSRF"
    let (status, results) = get_json(&format!("{base}/api/knowledge/search?q=CSRF&limit=5")).await;
    assert_eq!(status, StatusCode::OK);
    // Note: knowledge is stored via NATS → embedder in production;
    // the /api/conversation endpoint only broadcasts, not stores directly.
    // So this verifies the endpoint returns 200 with an array (may be empty
    // without the embedder running).
    assert!(results.is_array(), "search should return an array");
}

// ── Scenario 5: Events list (failures endpoint) ───────────────────────────────

#[tokio::test]
async fn scenario_events_empty_on_fresh_store() {
    let (base, _) = start_server().await;

    let (status, body) = get_json(&format!("{base}/api/events")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_array().unwrap().len(), 0, "fresh store has no events");

    let (status, body) = get_json(&format!("{base}/api/events/failures")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_array().unwrap().len(), 0);
}

// ── Scenario 6: WebSocket receives TaskUpdate after PATCH ────────────────────

#[tokio::test]
async fn scenario_ws_receives_task_update() {
    let (base, port) = start_server().await;
    let ws_url = format!("ws://127.0.0.1:{port}/ws");

    // Connect WebSocket client
    let (mut ws, _) = connect_async(&ws_url).await.expect("WS connect");

    // Create + PATCH task
    let (_, body) = post_json(
        &format!("{base}/api/tasks"),
        serde_json::json!({ "description": "ws test task" }),
    )
    .await;
    let id = body["id"].as_str().unwrap().to_string();

    let client = reqwest::Client::new();
    client
        .patch(&format!("{base}/api/tasks/{id}"))
        .json(&serde_json::json!({
            "pr_url": "https://github.com/org/repo/pull/1",
            "branch_name": "agent-1/ws-test"
        }))
        .send()
        .await
        .expect("PATCH");

    // Wait for WsEvent::TaskUpdate over the WebSocket
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        if tokio::time::Instant::now() > deadline {
            panic!("Timed out waiting for TaskUpdate WsEvent");
        }

        let msg = tokio::time::timeout(Duration::from_millis(500), ws.next())
            .await;

        match msg {
            Ok(Some(Ok(Message::Text(text)))) => {
                let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                if v["type"] == "task_update" && v["task_id"] == id {
                    assert_eq!(v["status"], "done");
                    assert_eq!(v["pr_url"], "https://github.com/org/repo/pull/1");
                    return; // success
                }
            }
            _ => continue,
        }
    }
}

// ── Scenario 7: WebSocket receives ConversationTurn ──────────────────────────

#[tokio::test]
async fn scenario_ws_receives_conversation_turn() {
    let (base, port) = start_server().await;
    let ws_url = format!("ws://127.0.0.1:{port}/ws");

    let (mut ws, _) = connect_async(&ws_url).await.expect("WS connect");

    // POST conversation turn
    post_json(
        &format!("{base}/api/conversation"),
        serde_json::json!({
            "agent_id": "agent-7",
            "task_id": "task-7",
            "role": "assistant",
            "content": "I fixed the import error by adding the missing dependency.",
            "timestamp": "2026-03-27T12:00:00Z"
        }),
    )
    .await;

    // Wait for WsEvent::ConversationTurn
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        if tokio::time::Instant::now() > deadline {
            panic!("Timed out waiting for ConversationTurn WsEvent");
        }
        let msg = tokio::time::timeout(Duration::from_millis(500), ws.next()).await;
        match msg {
            Ok(Some(Ok(Message::Text(text)))) => {
                let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                if v["type"] == "conversation_turn" && v["agent_id"] == "agent-7" {
                    assert_eq!(v["role"], "assistant");
                    assert!(v["content"].as_str().unwrap().contains("import error"));
                    return;
                }
            }
            _ => continue,
        }
    }
}

// ── Scenario 8: Concurrent task creation (no duplicate IDs) ──────────────────

#[tokio::test]
async fn scenario_concurrent_task_creation() {
    let (base, _) = start_server().await;
    let base = Arc::new(base);

    let handles: Vec<_> = (0..10)
        .map(|i| {
            let base = Arc::clone(&base);
            tokio::spawn(async move {
                let (_, body) = post_json(
                    &format!("{base}/api/tasks"),
                    serde_json::json!({ "description": format!("concurrent task {i}") }),
                )
                .await;
                body["id"].as_str().unwrap().to_string()
            })
        })
        .collect();

    let mut ids = Vec::new();
    for h in handles {
        ids.push(h.await.unwrap());
    }

    // All IDs must be unique
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), 10, "all task IDs must be unique");
}
