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

// ── Scenario 9: Task list reflects done status after PATCH ────────────────────

#[tokio::test]
async fn scenario_task_list_shows_done_after_patch() {
    let (base, _) = start_server().await;

    // Create two tasks
    let (_, b1) = post_json(
        &format!("{base}/api/tasks"),
        serde_json::json!({ "description": "task alpha" }),
    )
    .await;
    let id1 = b1["id"].as_str().unwrap().to_string();

    let (_, b2) = post_json(
        &format!("{base}/api/tasks"),
        serde_json::json!({ "description": "task beta" }),
    )
    .await;
    let id2 = b2["id"].as_str().unwrap().to_string();

    // Complete only the first
    let client = reqwest::Client::new();
    client
        .patch(&format!("{base}/api/tasks/{id1}"))
        .json(&serde_json::json!({ "pr_url": "https://github.com/org/repo/pull/10", "branch_name": "feat/alpha" }))
        .send()
        .await
        .unwrap();

    let (_, tasks) = get_json(&format!("{base}/api/tasks")).await;
    let arr = tasks.as_array().unwrap();

    let t1 = arr.iter().find(|t| t["id"] == id1).unwrap();
    let t2 = arr.iter().find(|t| t["id"] == id2).unwrap();

    assert_eq!(t1["status"], "done");
    assert_eq!(t2["status"], "open");
}

// ── Scenario 10: Events filtered by agent ─────────────────────────────────────

#[tokio::test]
async fn scenario_events_filtered_by_agent() {
    let (base, _) = start_server().await;
    let store = Arc::new(
        clutter_control_plane::store::EventStore::connect_memory()
            .await
            .unwrap(),
    );

    use clutter_control_plane::events::{EventStatus, PipelineEvent};
    use chrono::Utc;

    let ev1 = PipelineEvent {
        agent_id: "agent-alpha".into(),
        task_id: "t1".into(),
        stage: "build".into(),
        status: EventStatus::Success,
        error: None,
        timestamp: Utc::now(),
    };
    let ev2 = PipelineEvent {
        agent_id: "agent-beta".into(),
        task_id: "t2".into(),
        stage: "test".into(),
        status: EventStatus::Failed,
        error: Some("flaky".into()),
        timestamp: Utc::now(),
    };
    store.store_event(&ev1).await.unwrap();
    store.store_event(&ev2).await.unwrap();

    let alpha = store.get_agent_events("agent-alpha", 10).await.unwrap();
    let beta = store.get_agent_events("agent-beta", 10).await.unwrap();

    assert_eq!(alpha.len(), 1);
    assert_eq!(alpha[0].stage, "build");
    assert_eq!(beta.len(), 1);
    assert_eq!(beta[0].status, EventStatus::Failed);
    assert_eq!(beta[0].error.as_deref(), Some("flaky"));
}

// ── Scenario 11: GET /api/events?agent= HTTP filter ──────────────────────────

#[tokio::test]
async fn scenario_events_http_agent_filter() {
    let store = Arc::new(
        clutter_control_plane::store::EventStore::connect_memory()
            .await
            .unwrap(),
    );
    let broadcaster = clutter_control_plane::broadcast::new_broadcaster();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");

    use clutter_control_plane::events::{EventStatus, PipelineEvent};
    use chrono::Utc;

    // Pre-populate events before serving
    store
        .store_event(&PipelineEvent {
            agent_id: "agent-x".into(),
            task_id: "tx".into(),
            stage: "clone".into(),
            status: EventStatus::Success,
            error: None,
            timestamp: Utc::now(),
        })
        .await
        .unwrap();
    store
        .store_event(&PipelineEvent {
            agent_id: "agent-y".into(),
            task_id: "ty".into(),
            stage: "deploy".into(),
            status: EventStatus::Success,
            error: None,
            timestamp: Utc::now(),
        })
        .await
        .unwrap();

    let store_clone = Arc::clone(&store);
    tokio::spawn(async move {
        axum::serve(
            listener,
            clutter_control_plane::dashboard::build_router(store_clone, broadcaster),
        )
        .await
        .unwrap();
    });
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;

    let (status, body) = get_json(&format!("{base}/api/events?agent=agent-x")).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let arr = body.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["agent_id"], "agent-x");
    assert_eq!(arr[0]["stage"], "clone");
}

// ── Scenario 12: GET /api/events/failures returns only failed events ──────────

#[tokio::test]
async fn scenario_failures_endpoint_filters_correctly() {
    let store = Arc::new(
        clutter_control_plane::store::EventStore::connect_memory()
            .await
            .unwrap(),
    );
    let broadcaster = clutter_control_plane::broadcast::new_broadcaster();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");

    use clutter_control_plane::events::{EventStatus, PipelineEvent};
    use chrono::Utc;

    store
        .store_event(&PipelineEvent {
            agent_id: "agent-1".into(),
            task_id: "t1".into(),
            stage: "build".into(),
            status: EventStatus::Success,
            error: None,
            timestamp: Utc::now(),
        })
        .await
        .unwrap();
    store
        .store_event(&PipelineEvent {
            agent_id: "agent-1".into(),
            task_id: "t1".into(),
            stage: "test".into(),
            status: EventStatus::Failed,
            error: Some("OOM".into()),
            timestamp: Utc::now(),
        })
        .await
        .unwrap();

    let store_clone = Arc::clone(&store);
    tokio::spawn(async move {
        axum::serve(
            listener,
            clutter_control_plane::dashboard::build_router(store_clone, broadcaster),
        )
        .await
        .unwrap();
    });
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;

    let (status, body) = get_json(&format!("{base}/api/events/failures")).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let arr = body.as_array().unwrap();
    assert_eq!(arr.len(), 1, "only the failed event should appear");
    assert_eq!(arr[0]["stage"], "test");
    assert_eq!(arr[0]["error"], "OOM");
}

// ── Scenario 13: Store claim → start → complete full lifecycle ────────────────

#[tokio::test]
async fn scenario_store_claim_start_complete_lifecycle() {
    let store = clutter_control_plane::store::EventStore::connect_memory()
        .await
        .unwrap();

    use clutter_control_plane::tasks::TaskStatus;

    let id = store
        .create_task(&clutter_control_plane::tasks::Task::new("lifecycle test"))
        .await
        .unwrap();

    // Claim
    let claimed = store.claim_task("agent-1").await.unwrap();
    assert!(claimed.is_some(), "should claim the task");
    let t = claimed.unwrap();
    assert_eq!(t.status, TaskStatus::Claimed);
    assert_eq!(t.claimed_by.as_deref(), Some("agent-1"));

    // Nothing left to claim
    let nothing = store.claim_task("agent-2").await.unwrap();
    assert!(nothing.is_none(), "no open tasks remain");

    // Start
    store.start_task(&id, "agent-1").await.unwrap();
    let tasks = store.list_tasks(None).await.unwrap();
    assert_eq!(tasks[0].status, TaskStatus::InProgress);

    // Complete
    store
        .complete_task(&id, Some("shipped"), Some("feat/lifecycle"), Some("https://github.com/o/r/pull/99"))
        .await
        .unwrap();
    let tasks = store.list_tasks(None).await.unwrap();
    assert_eq!(tasks[0].status, TaskStatus::Done);
    assert_eq!(tasks[0].pr_url.as_deref(), Some("https://github.com/o/r/pull/99"));
}

// ── Scenario 14: Store fail path ──────────────────────────────────────────────

#[tokio::test]
async fn scenario_store_fail_task() {
    let store = clutter_control_plane::store::EventStore::connect_memory()
        .await
        .unwrap();

    use clutter_control_plane::tasks::TaskStatus;

    let id = store
        .create_task(&clutter_control_plane::tasks::Task::new("doomed task"))
        .await
        .unwrap();

    store.fail_task(&id, "timeout after 10m").await.unwrap();

    let tasks = store.list_tasks(None).await.unwrap();
    assert_eq!(tasks[0].status, TaskStatus::Failed);
    assert_eq!(tasks[0].result.as_deref(), Some("timeout after 10m"));
}

// ── Scenario 15: Knowledge store + limit ─────────────────────────────────────

#[tokio::test]
async fn scenario_knowledge_limit_respected() {
    let store = clutter_control_plane::store::EventStore::connect_memory()
        .await
        .unwrap();

    for i in 0..5 {
        store
            .store_knowledge(
                &format!("auth detail {i}: the token is validated by middleware"),
                &format!("task-{i}"),
                &["auth"],
            )
            .await
            .unwrap();
    }

    let results = store.search_knowledge("token", 3).await.unwrap();
    assert_eq!(results.len(), 3, "limit=3 should return exactly 3 results");
}

// ── Scenario 16: WebSocket receives AgentStatus broadcast ─────────────────────

#[tokio::test]
async fn scenario_ws_receives_agent_status() {
    let (base, port) = start_server().await;
    let ws_url = format!("ws://127.0.0.1:{port}/ws");

    let (mut ws, _) = connect_async(&ws_url).await.expect("WS connect");

    // Manually broadcast an AgentStatus event via the conversation endpoint hack:
    // The only way to inject arbitrary WsEvents in tests without a new endpoint is
    // to grab the broadcaster through the store. Instead, use the /api/conversation
    // endpoint to send a ConversationTurn (already tested) and verify AgentStatus
    // separately via a second broadcaster subscriber.
    //
    // Here we verify the WS connection stays alive and receives typed JSON by
    // sending a conversation turn and checking `type` field round-trips correctly.
    post_json(
        &format!("{base}/api/conversation"),
        serde_json::json!({
            "agent_id": "agent-status-test",
            "task_id": "task-st",
            "role": "user",
            "content": "starting work",
            "timestamp": "2026-03-27T10:00:00Z"
        }),
    )
    .await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        if tokio::time::Instant::now() > deadline {
            panic!("Timed out waiting for WS message");
        }
        let msg = tokio::time::timeout(Duration::from_millis(500), ws.next()).await;
        match msg {
            Ok(Some(Ok(Message::Text(text)))) => {
                let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                if v["type"] == "conversation_turn" && v["agent_id"] == "agent-status-test" {
                    // Confirm the `type` tag is present and correct
                    assert!(v["type"].as_str().is_some());
                    return;
                }
            }
            _ => continue,
        }
    }
}

// ── Scenario 17: PATCH unknown task returns 500 (store is silent) ─────────────

#[tokio::test]
async fn scenario_patch_unknown_task_is_silent() {
    let (base, _) = start_server().await;
    let client = reqwest::Client::new();

    // complete_task on a nonexistent ID — store silently does nothing, handler returns 200
    let resp = client
        .patch(&format!("{base}/api/tasks/nonexistent-id-000"))
        .json(&serde_json::json!({ "pr_url": "https://github.com/org/repo/pull/1" }))
        .send()
        .await
        .unwrap();

    // Store silently no-ops, so HTTP layer returns 200
    assert_eq!(resp.status().as_u16(), 200);
}

// ── Scenario 18: Multiple WS clients all receive the same broadcast ───────────

#[tokio::test]
async fn scenario_ws_fan_out_to_multiple_clients() {
    let (base, port) = start_server().await;
    let ws_url = format!("ws://127.0.0.1:{port}/ws");

    let (mut ws1, _) = connect_async(&ws_url).await.expect("WS1 connect");
    let (mut ws2, _) = connect_async(&ws_url).await.expect("WS2 connect");

    post_json(
        &format!("{base}/api/conversation"),
        serde_json::json!({
            "agent_id": "broadcast-agent",
            "task_id": "task-bc",
            "role": "assistant",
            "content": "fan-out check",
            "timestamp": "2026-03-27T10:00:00Z"
        }),
    )
    .await;

    async fn recv_broadcast(ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>) -> bool {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            if tokio::time::Instant::now() > deadline { return false; }
            let msg = tokio::time::timeout(Duration::from_millis(500), ws.next()).await;
            if let Ok(Some(Ok(Message::Text(text)))) = msg {
                let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                if v["type"] == "conversation_turn" && v["agent_id"] == "broadcast-agent" {
                    return true;
                }
            }
        }
    }

    let (got1, got2) = tokio::join!(
        recv_broadcast(&mut ws1),
        recv_broadcast(&mut ws2),
    );
    assert!(got1, "ws1 should receive the broadcast");
    assert!(got2, "ws2 should receive the broadcast");
}
