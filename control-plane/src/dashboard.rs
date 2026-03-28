use std::sync::Arc;

use axum::{
    Router,
    extract::{
        Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::{IntoResponse, Json},
    routing::{delete, get, post},
};
use serde::{Deserialize, Serialize};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tower_http::{cors::CorsLayer, services::ServeDir};
use tracing::info;

use crate::broadcast::{Broadcaster, WsEvent};
use crate::resources::ResourceMonitor;
use crate::store::EventStore;
use crate::tasks::Task;

// ── API Error type ──────────────────────────────────────────────────────────

/// Structured API error with proper HTTP status codes.
#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad_request(msg: impl Into<String>) -> Self {
        Self { status: StatusCode::BAD_REQUEST, message: msg.into() }
    }

    fn not_found(resource: &str, id: &str) -> Self {
        Self { status: StatusCode::NOT_FOUND, message: format!("{resource} '{id}' not found") }
    }

    fn conflict(msg: impl Into<String>) -> Self {
        Self { status: StatusCode::CONFLICT, message: msg.into() }
    }

    fn internal(err: anyhow::Error) -> Self {
        Self { status: StatusCode::INTERNAL_SERVER_ERROR, message: err.to_string() }
    }

    fn service_unavailable(msg: impl Into<String>) -> Self {
        Self { status: StatusCode::SERVICE_UNAVAILABLE, message: msg.into() }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> axum::response::Response {
        let body = serde_json::json!({
            "error": self.message,
            "status": self.status.as_u16(),
        });
        (self.status, Json(body)).into_response()
    }
}

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<EventStore>,
    pub broadcaster: Broadcaster,
    /// NATS URL for task-available notifications (None = no NATS)
    pub nats_url: Option<String>,
    pub resource_monitor: Option<ResourceMonitor>,
    /// Container backend: "docker" or "k8s"
    pub backend: String,
}

#[allow(dead_code)]
/// Build the Axum router — exposed for integration tests.
pub fn build_router(store: Arc<EventStore>, broadcaster: Broadcaster) -> Router {
    build_router_with_nats(store, broadcaster, None, None)
}

pub fn build_router_with_nats(
    store: Arc<EventStore>,
    broadcaster: Broadcaster,
    nats_url: Option<String>,
    resource_monitor: Option<ResourceMonitor>,
) -> Router {
    build_router_full(
        store,
        broadcaster,
        nats_url,
        resource_monitor,
        "docker".into(),
    )
}

pub fn build_router_full(
    store: Arc<EventStore>,
    broadcaster: Broadcaster,
    nats_url: Option<String>,
    resource_monitor: Option<ResourceMonitor>,
    backend: String,
) -> Router {
    let state = AppState {
        store,
        broadcaster,
        nats_url,
        resource_monitor,
        backend,
    };

    // Serve static files from ./static if the directory exists, falling back
    // gracefully when running from the repo root during development.
    let static_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("../static")))
        .unwrap_or_else(|| std::path::PathBuf::from("static"));
    let fallback_dir = std::path::PathBuf::from("control-plane/static");
    let serve_dir = if static_dir.exists() {
        static_dir
    } else {
        fallback_dir
    };

    Router::new()
        .route("/ws", get(ws_handler))
        .route("/api/tasks", get(list_tasks).post(create_task))
        .route(
            "/api/tasks/:id",
            get(get_task)
                .patch(patch_task)
                .put(update_task)
                .delete(delete_task),
        )
        .route("/api/tasks/:id/requeue", post(requeue_task))
        .route("/api/tasks/:id/heartbeat", post(heartbeat_task))
        .route("/api/tasks/:id/events", get(list_task_events))
        .route("/api/events", get(list_events))
        .route("/api/events/failures", get(list_failures))
        .route("/api/knowledge", get(list_knowledge).post(create_knowledge))
        .route("/api/knowledge/search", get(search_knowledge))
        .route("/api/knowledge/semantic", get(semantic_search))
        .route("/api/knowledge/browse", get(browse_knowledge))
        .route("/api/knowledge/:id", delete(delete_knowledge))
        .route("/api/projects", get(list_projects).post(create_project))
        .route(
            "/api/projects/:id",
            get(get_project).put(update_project).delete(delete_project),
        )
        .route(
            "/api/projects/:id/tasks",
            get(list_project_tasks).post(create_project_task),
        )
        .route("/api/projects/:id/stats", get(project_stats))
        .route(
            "/api/projects/:id/templates",
            get(list_templates).post(create_template),
        )
        .route("/api/templates/:id", delete(delete_template))
        .route("/api/conversation", post(ingest_conversation))
        .route("/api/agents/:id/kill", post(kill_agent))
        .route("/api/metrics", get(metrics))
        .route("/api/stats", get(stats))
        .route("/api/cluster", get(cluster_info))
        .route("/api/health", get(health))
        .nest_service("/", ServeDir::new(serve_dir))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

#[allow(dead_code)]
pub async fn serve(
    store: Arc<EventStore>,
    broadcaster: Broadcaster,
    port: u16,
    nats_url: Option<String>,
    resource_monitor: Option<ResourceMonitor>,
) -> anyhow::Result<()> {
    serve_with_backend(
        store,
        broadcaster,
        port,
        nats_url,
        resource_monitor,
        "docker".into(),
    )
    .await
}

pub async fn serve_with_backend(
    store: Arc<EventStore>,
    broadcaster: Broadcaster,
    port: u16,
    nats_url: Option<String>,
    resource_monitor: Option<ResourceMonitor>,
    backend: String,
) -> anyhow::Result<()> {
    let app = build_router_full(store, broadcaster, nats_url, resource_monitor, backend);

    let addr = format!("0.0.0.0:{port}");
    info!(addr = %addr, "Dashboard API + WebSocket listening");

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| anyhow::anyhow!("Failed to bind port {port}: {e}"))?;

    axum::serve(listener, app)
        .await
        .map_err(|e| anyhow::anyhow!("Server error: {e}"))?;

    Ok(())
}

// ── WebSocket ─────────────────────────────────────────────────────────────────

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, state.broadcaster))
}

async fn handle_ws(mut socket: WebSocket, broadcaster: Broadcaster) {
    let mut rx = BroadcastStream::new(broadcaster.subscribe());
    while let Some(Ok(event)) = rx.next().await {
        let msg = match serde_json::to_string(&event) {
            Ok(s) => Message::Text(s),
            Err(_) => continue,
        };
        if socket.send(msg).await.is_err() {
            break;
        }
    }
}

// ── Conversation ingest ───────────────────────────────────────────────────────

#[derive(Deserialize)]
struct ConversationTurn {
    agent_id: String,
    task_id: String,
    role: String,
    content: String,
    timestamp: String,
}

async fn ingest_conversation(
    State(state): State<AppState>,
    Json(turn): Json<ConversationTurn>,
) -> StatusCode {
    let _ = state.broadcaster.send(WsEvent::ConversationTurn {
        agent_id: turn.agent_id,
        task_id: turn.task_id,
        role: turn.role,
        content: turn.content,
        timestamp: turn.timestamp,
    });
    StatusCode::ACCEPTED
}

// ── Projects ─────────────────────────────────────────────────────────────────

async fn list_projects(
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::tasks::Project>>, ApiError> {
    state
        .store
        .list_projects()
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

#[derive(Deserialize)]
struct CreateProjectBody {
    name: String,
    repo_url: String,
    description: Option<String>,
}

async fn create_project(
    State(state): State<AppState>,
    Json(body): Json<CreateProjectBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if body.name.trim().is_empty() {
        return Err(ApiError::bad_request("Project name cannot be empty"));
    }
    if body.repo_url.trim().is_empty() {
        return Err(ApiError::bad_request("Project repo_url cannot be empty"));
    }
    let mut project = crate::tasks::Project::new(body.name, body.repo_url);
    project.description = body.description;
    let id = state
        .store
        .create_project(&project)
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(serde_json::json!({"id": id})))
}

async fn get_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<crate::tasks::Project>, ApiError> {
    match state.store.get_project(&id).await {
        Ok(Some(p)) => Ok(Json(p)),
        Ok(None) => Err(ApiError::not_found("Project", &id)),
        Err(e) => Err(ApiError::internal(e)),
    }
}

#[derive(Deserialize)]
struct UpdateProjectBody {
    name: Option<String>,
    repo_url: Option<String>,
    description: Option<serde_json::Value>,
}

async fn update_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateProjectBody>,
) -> Result<StatusCode, ApiError> {
    // Verify project exists
    state
        .store
        .get_project(&id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Project", &id))?;

    if let Some(ref name) = body.name {
        if name.trim().is_empty() {
            return Err(ApiError::bad_request("Project name cannot be empty"));
        }
    }
    if let Some(ref url) = body.repo_url {
        if url.trim().is_empty() {
            return Err(ApiError::bad_request("Project repo_url cannot be empty"));
        }
    }

    let desc: Option<Option<&str>> = match &body.description {
        None => None,
        Some(serde_json::Value::Null) => Some(None),
        Some(serde_json::Value::String(s)) => Some(Some(s.as_str())),
        _ => None,
    };
    state
        .store
        .update_project(&id, body.name.as_deref(), body.repo_url.as_deref(), desc)
        .await
        .map_err(ApiError::internal)?;
    Ok(StatusCode::OK)
}

async fn delete_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    // Verify project exists
    state
        .store
        .get_project(&id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Project", &id))?;

    state
        .store
        .delete_project(&id)
        .await
        .map_err(ApiError::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_project_tasks(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<Task>>, ApiError> {
    // Verify project exists
    state
        .store
        .get_project(&project_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Project", &project_id))?;

    state
        .store
        .list_project_tasks(&project_id)
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

#[derive(Deserialize)]
struct CreateProjectTaskBody {
    description: String,
}

async fn create_project_task(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<CreateProjectTaskBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if body.description.trim().is_empty() {
        return Err(ApiError::bad_request("Task description cannot be empty"));
    }

    // Look up project to get repo_url
    let project = state
        .store
        .get_project(&project_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Project", &project_id))?;

    let task = Task::new(body.description)
        .with_repo(project.repo_url)
        .with_project(&project_id);

    let id = state
        .store
        .create_task(&task)
        .await
        .map_err(ApiError::internal)?;

    if let Some(ref nurl) = state.nats_url {
        let nurl = nurl.clone();
        let id2 = id.clone();
        tokio::spawn(async move {
            let _ = crate::nats::publish_task_available(&nurl, &id2).await;
        });
    }

    Ok(Json(serde_json::json!({"id": id})))
}

async fn project_stats(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<crate::store::ProjectStats>, ApiError> {
    // Verify project exists
    state
        .store
        .get_project(&project_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Project", &project_id))?;

    state
        .store
        .get_project_stats(&project_id)
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

// ── Task templates ───────────────────────────────────────────────────────────

async fn list_templates(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<crate::store::TaskTemplate>>, ApiError> {
    // Verify project exists
    state
        .store
        .get_project(&project_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Project", &project_id))?;

    state
        .store
        .list_templates(&project_id)
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

#[derive(Deserialize)]
struct CreateTemplateBody {
    name: String,
    description: String,
}

async fn create_template(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<CreateTemplateBody>,
) -> Result<StatusCode, ApiError> {
    if body.name.trim().is_empty() {
        return Err(ApiError::bad_request("Template name cannot be empty"));
    }
    if body.description.trim().is_empty() {
        return Err(ApiError::bad_request("Template description cannot be empty"));
    }

    // Verify project exists
    state
        .store
        .get_project(&project_id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Project", &project_id))?;

    state
        .store
        .create_template(&project_id, &body.name, &body.description)
        .await
        .map(|_| StatusCode::CREATED)
        .map_err(ApiError::internal)
}

async fn delete_template(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .store
        .delete_template(&id)
        .await
        .map(|_| StatusCode::NO_CONTENT)
        .map_err(ApiError::internal)
}

// ── Tasks ─────────────────────────────────────────────────────────────────────

async fn list_tasks(
    State(state): State<AppState>,
) -> Result<Json<Vec<Task>>, ApiError> {
    state
        .store
        .list_tasks(None)
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

#[derive(Deserialize)]
struct CreateTaskBody {
    description: String,
    repo_url: Option<String>,
}

async fn create_task(
    State(state): State<AppState>,
    Json(body): Json<CreateTaskBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if body.description.trim().is_empty() {
        return Err(ApiError::bad_request("Task description cannot be empty"));
    }
    let mut task = Task::new(body.description);
    if let Some(url) = body.repo_url {
        if url.trim().is_empty() {
            return Err(ApiError::bad_request("Task repo_url cannot be empty when provided"));
        }
        task = task.with_repo(url);
    }
    let id = state
        .store
        .create_task(&task)
        .await
        .map_err(ApiError::internal)?;

    // Notify waiting agent workers via NATS (best-effort — ignore errors)
    if let Some(ref nurl) = state.nats_url {
        let nurl = nurl.clone();
        let id2 = id.clone();
        tokio::spawn(async move {
            let _ = crate::nats::publish_task_available(&nurl, &id2).await;
        });
    }

    Ok(Json(serde_json::json!({"id": id})))
}

#[derive(Deserialize)]
struct PatchTaskBody {
    pr_url: Option<String>,
    branch_name: Option<String>,
}

async fn patch_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PatchTaskBody>,
) -> Result<StatusCode, ApiError> {
    // Verify task exists
    let task = state
        .store
        .get_task(&id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Task", &id))?;

    // Only in-progress or claimed tasks can be completed
    if task.status == crate::tasks::TaskStatus::Done {
        return Err(ApiError::conflict(format!("Task '{id}' is already done")));
    }
    if task.status == crate::tasks::TaskStatus::Open {
        return Err(ApiError::conflict(format!("Task '{id}' has not been claimed yet")));
    }

    state
        .store
        .complete_task(
            &id,
            None,
            body.branch_name.as_deref(),
            body.pr_url.as_deref(),
        )
        .await
        .map_err(ApiError::internal)?;

    let _ = state.broadcaster.send(WsEvent::TaskUpdate {
        task_id: id,
        status: "done".into(),
        pr_url: body.pr_url,
        branch_name: body.branch_name,
    });

    Ok(StatusCode::OK)
}

async fn get_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Task>, ApiError> {
    match state.store.get_task(&id).await {
        Ok(Some(t)) => Ok(Json(t)),
        Ok(None) => Err(ApiError::not_found("Task", &id)),
        Err(e) => Err(ApiError::internal(e)),
    }
}

#[derive(Deserialize)]
struct UpdateTaskBody {
    description: Option<String>,
    /// Pass null explicitly to clear, omit to leave unchanged
    repo_url: Option<serde_json::Value>,
}

async fn update_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateTaskBody>,
) -> Result<StatusCode, ApiError> {
    // Verify task exists
    let task = state
        .store
        .get_task(&id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Task", &id))?;

    // Only open tasks can be edited
    if task.status != crate::tasks::TaskStatus::Open {
        return Err(ApiError::conflict(format!(
            "Task '{id}' cannot be updated in '{}' status — only open tasks can be edited",
            task.status
        )));
    }

    if let Some(ref desc) = body.description {
        if desc.trim().is_empty() {
            return Err(ApiError::bad_request("Task description cannot be empty"));
        }
    }

    // repo_url: None (field absent) = don't touch; Some(Value::Null) = clear; Some(Value::String) = set
    let repo_update: Option<Option<&str>> = match &body.repo_url {
        None => None,
        Some(serde_json::Value::Null) => Some(None),
        Some(serde_json::Value::String(s)) => Some(Some(s.as_str())),
        _ => None,
    };
    state
        .store
        .update_task(&id, body.description.as_deref(), repo_update)
        .await
        .map_err(ApiError::internal)?;

    let _ = state.broadcaster.send(WsEvent::TaskUpdate {
        task_id: id,
        status: "updated".into(),
        pr_url: None,
        branch_name: None,
    });
    Ok(StatusCode::OK)
}

async fn delete_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    // Verify task exists
    state
        .store
        .get_task(&id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Task", &id))?;

    state
        .store
        .delete_task(&id)
        .await
        .map_err(ApiError::internal)?;

    let _ = state.broadcaster.send(WsEvent::TaskUpdate {
        task_id: id,
        status: "deleted".into(),
        pr_url: None,
        branch_name: None,
    });
    Ok(StatusCode::NO_CONTENT)
}

async fn requeue_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    // Verify task exists and check status
    let task = state
        .store
        .get_task(&id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Task", &id))?;

    if task.status == crate::tasks::TaskStatus::Open {
        return Err(ApiError::conflict(format!("Task '{id}' is already open")));
    }

    state
        .store
        .requeue_task(&id)
        .await
        .map_err(ApiError::internal)?;

    let _ = state.broadcaster.send(WsEvent::TaskUpdate {
        task_id: id.clone(),
        status: "open".into(),
        pr_url: None,
        branch_name: None,
    });

    // Notify waiting workers
    if let Some(ref nurl) = state.nats_url {
        let nurl = nurl.clone();
        tokio::spawn(async move {
            let _ = crate::nats::publish_task_available(&nurl, &id).await;
        });
    }

    Ok(StatusCode::OK)
}

async fn heartbeat_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    // Verify task exists
    let task = state
        .store
        .get_task(&id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Task", &id))?;

    if !matches!(
        task.status,
        crate::tasks::TaskStatus::Claimed | crate::tasks::TaskStatus::InProgress
    ) {
        return Err(ApiError::conflict(format!(
            "Task '{id}' is not active (status: {})",
            task.status
        )));
    }

    state
        .store
        .heartbeat_task(&id)
        .await
        .map_err(ApiError::internal)?;
    Ok(StatusCode::NO_CONTENT)
}

// ── Events ────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct EventQuery {
    agent: Option<String>,
    limit: Option<usize>,
}

async fn list_events(
    State(state): State<AppState>,
    Query(q): Query<EventQuery>,
) -> Result<Json<Vec<crate::events::PipelineEvent>>, ApiError> {
    let limit = q.limit.unwrap_or(50);
    let events = if let Some(agent) = q.agent {
        state.store.get_agent_events(&agent, limit).await
    } else {
        state.store.get_all_events(limit).await
    };
    events
        .map(Json)
        .map_err(ApiError::internal)
}

async fn list_failures(
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::events::PipelineEvent>>, ApiError> {
    state
        .store
        .get_recent_failures(24)
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

async fn list_task_events(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<crate::events::PipelineEvent>>, ApiError> {
    // Verify task exists
    state
        .store
        .get_task(&id)
        .await
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Task", &id))?;

    state
        .store
        .get_task_events(&id, 200)
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

// ── Knowledge ─────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct KnowledgeQuery {
    q: String,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct KnowledgeListQuery {
    tag: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct CreateKnowledgeBody {
    content: String,
    source: String,
    tags: Option<Vec<String>>,
    agent_id: Option<String>,
    role: Option<String>,
    project_id: Option<String>,
    task_id: Option<String>,
}

async fn list_knowledge(
    State(state): State<AppState>,
    Query(q): Query<KnowledgeListQuery>,
) -> Result<Json<Vec<crate::store::KnowledgeChunk>>, ApiError> {
    state
        .store
        .list_knowledge(q.tag.as_deref(), q.limit.unwrap_or(50))
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

async fn create_knowledge(
    State(state): State<AppState>,
    Json(body): Json<CreateKnowledgeBody>,
) -> Result<StatusCode, ApiError> {
    if body.content.trim().is_empty() {
        return Err(ApiError::bad_request("Knowledge content cannot be empty"));
    }
    if body.source.trim().is_empty() {
        return Err(ApiError::bad_request("Knowledge source cannot be empty"));
    }
    let tags: Vec<&str> = body
        .tags
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|s| s.as_str())
        .collect();
    state
        .store
        .store_knowledge(
            &body.content,
            &body.source,
            &tags,
            body.agent_id.as_deref(),
            body.role.as_deref(),
            body.project_id.as_deref(),
            body.task_id.as_deref(),
        )
        .await
        .map(|_| StatusCode::CREATED)
        .map_err(ApiError::internal)
}

async fn search_knowledge(
    State(state): State<AppState>,
    Query(q): Query<KnowledgeQuery>,
) -> Result<Json<Vec<crate::store::KnowledgeChunk>>, ApiError> {
    if q.q.trim().is_empty() {
        return Err(ApiError::bad_request("Search query 'q' cannot be empty"));
    }
    state
        .store
        .search_knowledge(&q.q, q.limit.unwrap_or(5))
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

#[derive(Deserialize)]
struct SemanticQuery {
    q: String,
    limit: Option<usize>,
}

/// Semantic search — embeds the query via Ollama/OpenAI, then finds similar chunks.
/// Falls back to keyword search if embedding fails or no vectors stored.
async fn semantic_search(
    State(state): State<AppState>,
    Query(q): Query<SemanticQuery>,
) -> Result<Json<Vec<crate::store::KnowledgeChunk>>, ApiError> {
    if q.q.trim().is_empty() {
        return Err(ApiError::bad_request("Search query 'q' cannot be empty"));
    }

    let limit = q.limit.unwrap_or(10);

    // Try to embed the query
    let ollama_url =
        std::env::var("OLLAMA_URL").unwrap_or_else(|_| "http://localhost:11434".into());
    let openai_key = std::env::var("OPENAI_API_KEY").unwrap_or_default();

    let vector = embed_query(&q.q, &ollama_url, &openai_key).await;

    match vector {
        Some(v) => {
            let results = state
                .store
                .search_knowledge_vector(&v, limit)
                .await
                .map_err(ApiError::internal)?;

            // If vector search returned results, use them; otherwise fall back
            if results.is_empty() {
                state
                    .store
                    .search_knowledge(&q.q, limit)
                    .await
                    .map(Json)
                    .map_err(ApiError::internal)
            } else {
                Ok(Json(results))
            }
        }
        None => {
            // No embedding available — fall back to keyword search
            state
                .store
                .search_knowledge(&q.q, limit)
                .await
                .map(Json)
                .map_err(ApiError::internal)
        }
    }
}

/// Embed a query string via Ollama, falling back to OpenAI.
async fn embed_query(text: &str, ollama_url: &str, openai_key: &str) -> Option<Vec<f32>> {
    let client = reqwest::Client::new();

    // Try Ollama first
    if let Ok(resp) = client
        .post(format!("{ollama_url}/api/embeddings"))
        .json(&serde_json::json!({
            "model": "nomic-embed-text",
            "prompt": text,
        }))
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(body) = resp.json::<serde_json::Value>().await {
                if let Some(arr) = body.get("embedding").and_then(|e| e.as_array()) {
                    let vec: Vec<f32> = arr
                        .iter()
                        .filter_map(|v| v.as_f64().map(|f| f as f32))
                        .collect();
                    if !vec.is_empty() {
                        return Some(vec);
                    }
                }
            }
        }
    }

    // Fallback to OpenAI
    if !openai_key.is_empty() {
        if let Ok(resp) = client
            .post("https://api.openai.com/v1/embeddings")
            .header("Authorization", format!("Bearer {openai_key}"))
            .json(&serde_json::json!({
                "model": "text-embedding-3-small",
                "input": text,
            }))
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(body) = resp.json::<serde_json::Value>().await {
                    if let Some(arr) = body.pointer("/data/0/embedding").and_then(|e| e.as_array())
                    {
                        let vec: Vec<f32> = arr
                            .iter()
                            .filter_map(|v| v.as_f64().map(|f| f as f32))
                            .collect();
                        if !vec.is_empty() {
                            return Some(vec);
                        }
                    }
                }
            }
        }
    }

    None
}

#[derive(Deserialize)]
struct BrowseQuery {
    agent_id: Option<String>,
    role: Option<String>,
    tag: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

#[derive(Serialize)]
struct BrowseResponse {
    items: Vec<crate::store::KnowledgeChunk>,
    total: usize,
}

async fn browse_knowledge(
    State(state): State<AppState>,
    Query(q): Query<BrowseQuery>,
) -> Result<Json<BrowseResponse>, ApiError> {
    let (items, total) = state
        .store
        .list_knowledge_filtered(
            q.agent_id.as_deref(),
            q.role.as_deref(),
            q.tag.as_deref(),
            q.limit.unwrap_or(20),
            q.offset.unwrap_or(0),
        )
        .await
        .map_err(ApiError::internal)?;
    Ok(Json(BrowseResponse { items, total }))
}

async fn delete_knowledge(
    State(state): State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<StatusCode, ApiError> {
    state
        .store
        .delete_knowledge(&id)
        .await
        .map(|_| StatusCode::NO_CONTENT)
        .map_err(ApiError::internal)
}

async fn stats(
    State(state): State<AppState>,
) -> Result<Json<crate::store::Stats>, ApiError> {
    state
        .store
        .get_stats()
        .await
        .map(Json)
        .map_err(ApiError::internal)
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({"status": "ok"}))
}

async fn cluster_info(
    State(state): State<AppState>,
) -> Result<Json<crate::cluster::ClusterInfo>, ApiError> {
    let info = if state.backend == "k8s" {
        crate::cluster::get_cluster_info_k8s().await
    } else {
        crate::cluster::get_cluster_info_docker().await
    };
    info.map(Json)
        .map_err(ApiError::internal)
}

// ── Resource metrics ─────────────────────────────────────────────────────────

async fn metrics(
    State(state): State<AppState>,
) -> Result<Json<crate::resources::MetricsSnapshot>, (StatusCode, String)> {
    let monitor = state.resource_monitor.as_ref().ok_or((
        StatusCode::SERVICE_UNAVAILABLE,
        "Resource monitor not enabled".to_string(),
    ))?;

    monitor.snapshot().await.map(Json).ok_or((
        StatusCode::SERVICE_UNAVAILABLE,
        "No metrics available yet".to_string(),
    ))
}

// ── Agent kill ───────────────────────────────────────────────────────────────

async fn kill_agent(
    State(state): State<AppState>,
    Path(agent_id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // Find tasks claimed by or in-progress for this agent and fail them.
    let tasks = state
        .store
        .list_tasks(None)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut killed = 0u32;
    for task in tasks {
        if task.claimed_by.as_deref() == Some(&agent_id)
            && matches!(
                task.status,
                crate::tasks::TaskStatus::Claimed | crate::tasks::TaskStatus::InProgress
            )
        {
            if let Some(ref id) = task.id {
                let _ = state
                    .store
                    .fail_task(id, &format!("Killed via dashboard (agent {agent_id})"))
                    .await;

                let _ = state.broadcaster.send(WsEvent::TaskUpdate {
                    task_id: id.clone(),
                    status: "failed".into(),
                    pr_url: None,
                    branch_name: None,
                });

                killed += 1;
            }
        }
    }

    let _ = state.broadcaster.send(WsEvent::AgentStatus {
        agent_id: agent_id.clone(),
        status: "killed".into(),
        iteration: 0,
        current_step: None,
    });

    info!(agent = %agent_id, tasks_killed = killed, "Agent killed via dashboard");
    Ok(Json(
        serde_json::json!({"agent_id": agent_id, "tasks_failed": killed}),
    ))
}
