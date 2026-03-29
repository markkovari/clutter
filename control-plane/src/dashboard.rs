use std::sync::Arc;
use std::time::Instant;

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
use utoipa::OpenApi;

use crate::alerting::AlertEngine;
use crate::broadcast::{Broadcaster, WsEvent};
use crate::resources::ResourceMonitor;
use crate::store::EventStore;
use crate::tasks::Task;

/// Return a 400 JSON error: `{"error": "<msg>"}`.
fn bad_request(msg: impl Into<String>) -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({"error": msg.into()})),
    )
}

/// Basic check that a string looks like a URL (starts with http:// or https://).
fn is_valid_url(s: &str) -> bool {
    (s.starts_with("http://") || s.starts_with("https://")) && s.len() > "https://".len()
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
    /// Instant when the server started (for uptime calculation).
    pub started_at: Instant,
    /// Alert engine for recent fired alerts.
    pub alert_engine: Option<AlertEngine>,
}

// ── OpenAPI specification ────────────────────────────────────────────────────

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Clutter Control Plane API",
        version = "0.1.0",
        description = "Multi-agent orchestration system for parallelizing code changes across monorepos."
    ),
    paths(
        list_tasks, create_task, get_task, update_task, patch_task, delete_task,
        requeue_task, heartbeat_task, list_task_events, list_task_logs,
        list_events, list_failures,
        list_projects, create_project, get_project, update_project, delete_project,
        list_project_tasks, create_project_task, project_stats,
        list_templates, create_template, delete_template,
        list_knowledge, create_knowledge, search_knowledge, semantic_search,
        browse_knowledge, delete_knowledge,
        ingest_conversation, kill_agent, metrics, stats, cluster_info, health,
        health_deep, openapi_spec,
    ),
    components(schemas(
        crate::tasks::Task, crate::tasks::TaskStatus, crate::tasks::Project,
        crate::events::PipelineEvent, crate::events::EventStatus,
        crate::store::KnowledgeChunk, crate::store::ProjectStats,
        crate::store::LogEntry,
        crate::store::TaskTemplate, crate::store::Stats, crate::store::FailureStage,
        crate::cluster::ClusterInfo, crate::cluster::NodeInfo,
        crate::cluster::ClusterTotals, crate::cluster::AgentJobInfo,
        crate::resources::MetricsSnapshot, crate::resources::SystemMetrics,
        crate::resources::AgentMetrics,
        CreateTaskBody, CreateProjectBody, UpdateProjectBody, CreateProjectTaskBody,
        CreateTemplateBody, PatchTaskBody, UpdateTaskBody, CreateKnowledgeBody,
        ConversationTurn, BrowseResponse, IdResponse, HealthResponse,
        DeepHealthResponse, DeepHealthServices, ServiceCheck, KillAgentResponse,
    )),
    tags(
        (name = "tasks", description = "Task management — create, list, update, and lifecycle operations"),
        (name = "projects", description = "Project management — group tasks by repository"),
        (name = "events", description = "Pipeline event history"),
        (name = "knowledge", description = "Knowledge base — store, search, and browse agent knowledge"),
        (name = "templates", description = "Task templates for projects"),
        (name = "agents", description = "Agent lifecycle operations"),
        (name = "system", description = "Health, metrics, cluster info, and statistics"),
    )
)]
pub struct ApiDoc;

/// Build the Axum router — exposed for integration tests.
#[allow(dead_code)] // used via lib.rs in integration tests
pub fn build_router(store: Arc<EventStore>, broadcaster: Broadcaster) -> Router {
    build_router_with_nats(store, broadcaster, None, None)
}

#[allow(dead_code)] // used via lib.rs in integration tests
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
        None,
    )
}

pub fn build_router_full(
    store: Arc<EventStore>,
    broadcaster: Broadcaster,
    nats_url: Option<String>,
    resource_monitor: Option<ResourceMonitor>,
    backend: String,
    alert_engine: Option<AlertEngine>,
) -> Router {
    let state = AppState {
        store,
        broadcaster,
        nats_url,
        resource_monitor,
        backend,
        started_at: Instant::now(),
        alert_engine,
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
        .route("/api/tasks/:id/logs", get(list_task_logs))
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
        .route("/api/alerts", get(list_alerts))
        .route("/api/costs", get(cost_summary))
        .route("/api/metrics", get(metrics))
        .route("/metrics", get(prometheus_metrics))
        .route("/api/stats", get(stats))
        .route("/api/cluster", get(cluster_info))
        .route("/api/health", get(health))
        .route("/api/health/deep", get(health_deep))
        .route("/api/openapi.json", get(openapi_spec))
        .nest_service("/", ServeDir::new(serve_dir))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

pub async fn serve_with_backend(
    store: Arc<EventStore>,
    broadcaster: Broadcaster,
    port: u16,
    nats_url: Option<String>,
    resource_monitor: Option<ResourceMonitor>,
    backend: String,
    alert_engine: Option<AlertEngine>,
) -> anyhow::Result<()> {
    let app = build_router_full(
        store,
        broadcaster,
        nats_url,
        resource_monitor,
        backend,
        alert_engine,
    );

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

// ── OpenAPI spec endpoint ────────────────────────────────────────────────────

/// Serve the OpenAPI 3.1 JSON specification.
#[utoipa::path(
    get,
    path = "/api/openapi.json",
    tag = "system",
    responses(
        (status = 200, description = "OpenAPI specification", content_type = "application/json")
    )
)]
async fn openapi_spec() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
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

// ── Shared response schemas ─────────────────────────────────────────────────

/// Generic ID response returned when creating a resource.
#[derive(Serialize, utoipa::ToSchema)]
struct IdResponse {
    id: String,
}

/// Health check response.
#[derive(Serialize, utoipa::ToSchema)]
struct HealthResponse {
    status: String,
}

/// Individual service check result.
#[derive(Serialize, utoipa::ToSchema)]
struct ServiceCheck {
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// Deep health check response with per-service status and uptime.
#[derive(Serialize, utoipa::ToSchema)]
struct DeepHealthResponse {
    status: String,
    uptime_seconds: u64,
    services: DeepHealthServices,
}

#[derive(Serialize, utoipa::ToSchema)]
struct DeepHealthServices {
    surrealdb: ServiceCheck,
    nats: ServiceCheck,
}

/// Response from killing an agent.
#[derive(Serialize, utoipa::ToSchema)]
struct KillAgentResponse {
    agent_id: String,
    tasks_failed: u32,
}

// ── Conversation ingest ───────────────────────────────────────────────────────

#[derive(Deserialize, utoipa::ToSchema)]
struct ConversationTurn {
    /// Unique identifier of the agent sending this turn.
    agent_id: String,
    /// Task ID this conversation turn belongs to.
    task_id: String,
    /// Role of the speaker (e.g. "user", "assistant").
    role: String,
    /// Content of the conversation turn.
    content: String,
    /// ISO 8601 timestamp of when the turn occurred.
    timestamp: String,
}

/// Ingest a conversation turn from an agent and broadcast it via WebSocket.
#[utoipa::path(
    post,
    path = "/api/conversation",
    tag = "agents",
    request_body = ConversationTurn,
    responses(
        (status = 202, description = "Conversation turn accepted")
    )
)]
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

/// List all projects.
#[utoipa::path(
    get,
    path = "/api/projects",
    tag = "projects",
    responses(
        (status = 200, description = "List of all projects", body = Vec<crate::tasks::Project>),
        (status = 500, description = "Internal server error")
    )
)]
async fn list_projects(
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::tasks::Project>>, (StatusCode, String)> {
    state
        .store
        .list_projects()
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[derive(Deserialize, utoipa::ToSchema)]
struct CreateProjectBody {
    /// Human-readable project name.
    name: String,
    /// Git repository URL for this project.
    repo_url: String,
    /// Optional project description.
    description: Option<String>,
}

/// Create a new project.
#[utoipa::path(
    post,
    path = "/api/projects",
    tag = "projects",
    request_body = CreateProjectBody,
    responses(
        (status = 200, description = "Project created", body = IdResponse),
        (status = 400, description = "Validation error"),
        (status = 500, description = "Internal server error")
    )
)]
async fn create_project(
    State(state): State<AppState>,
    Json(body): Json<CreateProjectBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    // -- validation --
    if body.name.trim().is_empty() {
        return Err(bad_request("name must not be empty"));
    }
    if !is_valid_url(&body.repo_url) {
        return Err(bad_request("repo_url must be a valid HTTP(S) URL"));
    }
    if let Some(ref desc) = body.description {
        if desc.trim().is_empty() {
            return Err(bad_request("description must not be empty when provided"));
        }
        if desc.len() > 500 {
            return Err(bad_request("description must be under 500 characters"));
        }
    }

    let mut project = crate::tasks::Project::new(body.name, body.repo_url);
    project.description = body.description;
    let id = state.store.create_project(&project).await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
    })?;
    Ok(Json(serde_json::json!({"id": id})))
}

/// Get a project by ID.
#[utoipa::path(
    get,
    path = "/api/projects/{id}",
    tag = "projects",
    params(("id" = String, Path, description = "Project ID")),
    responses(
        (status = 200, description = "Project found", body = crate::tasks::Project),
        (status = 404, description = "Project not found"),
        (status = 500, description = "Internal server error")
    )
)]
async fn get_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<crate::tasks::Project>, (StatusCode, String)> {
    match state.store.get_project(&id).await {
        Ok(Some(p)) => Ok(Json(p)),
        Ok(None) => Err((StatusCode::NOT_FOUND, format!("Project {id} not found"))),
        Err(e) => Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
}

#[derive(Deserialize, utoipa::ToSchema)]
struct UpdateProjectBody {
    /// New project name (omit to leave unchanged).
    name: Option<String>,
    /// New repository URL (omit to leave unchanged).
    repo_url: Option<String>,
    /// New description — pass null to clear, omit to leave unchanged.
    #[schema(value_type = Option<String>)]
    description: Option<serde_json::Value>,
}

/// Update a project by ID.
#[utoipa::path(
    put,
    path = "/api/projects/{id}",
    tag = "projects",
    params(("id" = String, Path, description = "Project ID")),
    request_body = UpdateProjectBody,
    responses(
        (status = 200, description = "Project updated"),
        (status = 500, description = "Internal server error")
    )
)]
async fn update_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateProjectBody>,
) -> Result<StatusCode, (StatusCode, String)> {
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
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(StatusCode::OK)
}

/// Delete a project by ID.
#[utoipa::path(
    delete,
    path = "/api/projects/{id}",
    tag = "projects",
    params(("id" = String, Path, description = "Project ID")),
    responses(
        (status = 204, description = "Project deleted"),
        (status = 500, description = "Internal server error")
    )
)]
async fn delete_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    state
        .store
        .delete_project(&id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

/// List all tasks belonging to a project.
#[utoipa::path(
    get,
    path = "/api/projects/{id}/tasks",
    tag = "projects",
    params(("id" = String, Path, description = "Project ID")),
    responses(
        (status = 200, description = "List of project tasks", body = Vec<Task>),
        (status = 500, description = "Internal server error")
    )
)]
async fn list_project_tasks(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<Task>>, (StatusCode, String)> {
    state
        .store
        .list_project_tasks(&project_id)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[derive(Deserialize, utoipa::ToSchema)]
struct CreateProjectTaskBody {
    /// Task description — what the agent should do.
    description: String,
}

/// Create a new task within a project, inheriting its repo_url.
#[utoipa::path(
    post,
    path = "/api/projects/{id}/tasks",
    tag = "projects",
    params(("id" = String, Path, description = "Project ID")),
    request_body = CreateProjectTaskBody,
    responses(
        (status = 200, description = "Task created", body = IdResponse),
        (status = 404, description = "Project not found"),
        (status = 500, description = "Internal server error")
    )
)]
async fn create_project_task(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<CreateProjectTaskBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // Look up project to get repo_url
    let project = state
        .store
        .get_project(&project_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .ok_or((
            StatusCode::NOT_FOUND,
            format!("Project {project_id} not found"),
        ))?;

    let task = Task::new(body.description)
        .with_repo(project.repo_url)
        .with_project(&project_id);

    let id = state
        .store
        .create_task(&task)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if let Some(ref nurl) = state.nats_url {
        let nurl = nurl.clone();
        let id2 = id.clone();
        tokio::spawn(async move {
            let _ = crate::nats::publish_task_available(&nurl, &id2).await;
        });
    }

    Ok(Json(serde_json::json!({"id": id})))
}

/// Get statistics for a project (task counts, knowledge count).
#[utoipa::path(
    get,
    path = "/api/projects/{id}/stats",
    tag = "projects",
    params(("id" = String, Path, description = "Project ID")),
    responses(
        (status = 200, description = "Project statistics", body = crate::store::ProjectStats),
        (status = 500, description = "Internal server error")
    )
)]
async fn project_stats(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<crate::store::ProjectStats>, (StatusCode, String)> {
    state
        .store
        .get_project_stats(&project_id)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Get cost summary across all projects.
#[utoipa::path(
    get,
    path = "/api/costs",
    tag = "costs",
    responses(
        (status = 200, description = "Cost summary", body = crate::store::CostSummary),
        (status = 500, description = "Internal server error")
    )
)]
async fn cost_summary(
    State(state): State<AppState>,
) -> Result<Json<crate::store::CostSummary>, (StatusCode, String)> {
    state
        .store
        .get_cost_summary()
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

// ── Task templates ───────────────────────────────────────────────────────────

/// List task templates for a project.
#[utoipa::path(
    get,
    path = "/api/projects/{id}/templates",
    tag = "templates",
    params(("id" = String, Path, description = "Project ID")),
    responses(
        (status = 200, description = "List of templates", body = Vec<crate::store::TaskTemplate>),
        (status = 500, description = "Internal server error")
    )
)]
async fn list_templates(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<crate::store::TaskTemplate>>, (StatusCode, String)> {
    state
        .store
        .list_templates(&project_id)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[derive(Deserialize, utoipa::ToSchema)]
struct CreateTemplateBody {
    /// Template name.
    name: String,
    /// Template description — becomes the task description when instantiated.
    description: String,
}

/// Create a task template within a project.
#[utoipa::path(
    post,
    path = "/api/projects/{id}/templates",
    tag = "templates",
    params(("id" = String, Path, description = "Project ID")),
    request_body = CreateTemplateBody,
    responses(
        (status = 201, description = "Template created"),
        (status = 500, description = "Internal server error")
    )
)]
async fn create_template(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<CreateTemplateBody>,
) -> Result<StatusCode, (StatusCode, String)> {
    state
        .store
        .create_template(&project_id, &body.name, &body.description)
        .await
        .map(|_| StatusCode::CREATED)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Delete a task template by ID.
#[utoipa::path(
    delete,
    path = "/api/templates/{id}",
    tag = "templates",
    params(("id" = String, Path, description = "Template ID")),
    responses(
        (status = 204, description = "Template deleted"),
        (status = 500, description = "Internal server error")
    )
)]
async fn delete_template(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    state
        .store
        .delete_template(&id)
        .await
        .map(|_| StatusCode::NO_CONTENT)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

// ── Tasks ─────────────────────────────────────────────────────────────────────

/// List all tasks across all projects.
#[utoipa::path(
    get,
    path = "/api/tasks",
    tag = "tasks",
    responses(
        (status = 200, description = "List of all tasks", body = Vec<Task>),
        (status = 500, description = "Internal server error")
    )
)]
async fn list_tasks(
    State(state): State<AppState>,
) -> Result<Json<Vec<Task>>, (StatusCode, String)> {
    state
        .store
        .list_tasks(None)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[derive(Deserialize, utoipa::ToSchema)]
struct CreateTaskBody {
    /// Task description — what the agent should do.
    description: String,
    /// Optional Git repository URL (overrides project default).
    repo_url: Option<String>,
}

/// Create a new standalone task (not attached to a project).
#[utoipa::path(
    post,
    path = "/api/tasks",
    tag = "tasks",
    request_body = CreateTaskBody,
    responses(
        (status = 200, description = "Task created", body = IdResponse),
        (status = 400, description = "Validation error"),
        (status = 500, description = "Internal server error")
    )
)]
async fn create_task(
    State(state): State<AppState>,
    Json(body): Json<CreateTaskBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    // -- validation --
    if body.description.trim().is_empty() {
        return Err(bad_request("description must not be empty"));
    }
    if body.description.len() > 500 {
        return Err(bad_request("description must be under 500 characters"));
    }
    if let Some(ref url) = body.repo_url
        && !is_valid_url(url)
    {
        return Err(bad_request("repo_url must be a valid HTTP(S) URL"));
    }

    let mut task = Task::new(body.description);
    if let Some(url) = body.repo_url {
        task = task.with_repo(url);
    }
    let id = state.store.create_task(&task).await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        )
    })?;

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

#[derive(Deserialize, utoipa::ToSchema)]
struct PatchTaskBody {
    /// Pull request URL to associate with the completed task.
    pr_url: Option<String>,
    /// Git branch name the agent worked on.
    branch_name: Option<String>,
}

/// Patch a task with completion metadata (pr_url, branch_name) and mark it done.
#[utoipa::path(
    patch,
    path = "/api/tasks/{id}",
    tag = "tasks",
    params(("id" = String, Path, description = "Task ID")),
    request_body = PatchTaskBody,
    responses(
        (status = 200, description = "Task patched"),
        (status = 500, description = "Internal server error")
    )
)]
async fn patch_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PatchTaskBody>,
) -> Result<StatusCode, (StatusCode, String)> {
    state
        .store
        .complete_task(
            &id,
            None,
            body.branch_name.as_deref(),
            body.pr_url.as_deref(),
        )
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let _ = state.broadcaster.send(WsEvent::TaskUpdate {
        task_id: id,
        status: "done".into(),
        pr_url: body.pr_url,
        branch_name: body.branch_name,
    });

    Ok(StatusCode::OK)
}

/// Get a task by ID.
#[utoipa::path(
    get,
    path = "/api/tasks/{id}",
    tag = "tasks",
    params(("id" = String, Path, description = "Task ID")),
    responses(
        (status = 200, description = "Task found", body = Task),
        (status = 404, description = "Task not found"),
        (status = 500, description = "Internal server error")
    )
)]
async fn get_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Task>, (StatusCode, String)> {
    match state.store.get_task(&id).await {
        Ok(Some(t)) => Ok(Json(t)),
        Ok(None) => Err((StatusCode::NOT_FOUND, format!("Task {id} not found"))),
        Err(e) => Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
}

#[derive(Deserialize, utoipa::ToSchema)]
struct UpdateTaskBody {
    /// New task description (omit to leave unchanged).
    description: Option<String>,
    /// New repository URL — pass null to clear, omit to leave unchanged.
    #[schema(value_type = Option<String>)]
    repo_url: Option<serde_json::Value>,
}

/// Update a task's description and/or repo_url.
#[utoipa::path(
    put,
    path = "/api/tasks/{id}",
    tag = "tasks",
    params(("id" = String, Path, description = "Task ID")),
    request_body = UpdateTaskBody,
    responses(
        (status = 200, description = "Task updated"),
        (status = 500, description = "Internal server error")
    )
)]
async fn update_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateTaskBody>,
) -> Result<StatusCode, (StatusCode, String)> {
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
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let _ = state.broadcaster.send(WsEvent::TaskUpdate {
        task_id: id,
        status: "updated".into(),
        pr_url: None,
        branch_name: None,
    });
    Ok(StatusCode::OK)
}

/// Delete a task by ID.
#[utoipa::path(
    delete,
    path = "/api/tasks/{id}",
    tag = "tasks",
    params(("id" = String, Path, description = "Task ID")),
    responses(
        (status = 204, description = "Task deleted"),
        (status = 500, description = "Internal server error")
    )
)]
async fn delete_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    state
        .store
        .delete_task(&id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let _ = state.broadcaster.send(WsEvent::TaskUpdate {
        task_id: id,
        status: "deleted".into(),
        pr_url: None,
        branch_name: None,
    });
    Ok(StatusCode::NO_CONTENT)
}

/// Requeue a failed task, resetting it to "open" status for retry.
#[utoipa::path(
    post,
    path = "/api/tasks/{id}/requeue",
    tag = "tasks",
    params(("id" = String, Path, description = "Task ID")),
    responses(
        (status = 200, description = "Task requeued"),
        (status = 500, description = "Internal server error")
    )
)]
async fn requeue_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    state
        .store
        .requeue_task(&id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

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

/// Send a heartbeat for an in-progress task to prevent timeout.
#[utoipa::path(
    post,
    path = "/api/tasks/{id}/heartbeat",
    tag = "tasks",
    params(("id" = String, Path, description = "Task ID")),
    responses(
        (status = 204, description = "Heartbeat recorded"),
        (status = 500, description = "Internal server error")
    )
)]
async fn heartbeat_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    state
        .store
        .heartbeat_task(&id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

// ── Events ────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct EventQuery {
    agent: Option<String>,
    limit: Option<usize>,
}

/// List pipeline events, optionally filtered by agent.
#[utoipa::path(
    get,
    path = "/api/events",
    tag = "events",
    params(
        ("agent" = Option<String>, Query, description = "Filter events by agent ID"),
        ("limit" = Option<usize>, Query, description = "Maximum number of events to return (default 50)")
    ),
    responses(
        (status = 200, description = "List of pipeline events", body = Vec<crate::events::PipelineEvent>),
        (status = 500, description = "Internal server error")
    )
)]
async fn list_events(
    State(state): State<AppState>,
    Query(q): Query<EventQuery>,
) -> Result<Json<Vec<crate::events::PipelineEvent>>, (StatusCode, String)> {
    let limit = q.limit.unwrap_or(50);
    let events = if let Some(agent) = q.agent {
        state.store.get_agent_events(&agent, limit).await
    } else {
        state.store.get_all_events(limit).await
    };
    events
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// List pipeline events with failure status from the last 24 hours.
#[utoipa::path(
    get,
    path = "/api/events/failures",
    tag = "events",
    responses(
        (status = 200, description = "List of failed events from the last 24 hours", body = Vec<crate::events::PipelineEvent>),
        (status = 500, description = "Internal server error")
    )
)]
async fn list_failures(
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::events::PipelineEvent>>, (StatusCode, String)> {
    state
        .store
        .get_recent_failures(24)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// List pipeline events for a specific task.
#[utoipa::path(
    get,
    path = "/api/tasks/{id}/events",
    tag = "events",
    params(("id" = String, Path, description = "Task ID")),
    responses(
        (status = 200, description = "List of events for this task", body = Vec<crate::events::PipelineEvent>),
        (status = 500, description = "Internal server error")
    )
)]
async fn list_task_events(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<crate::events::PipelineEvent>>, (StatusCode, String)> {
    state
        .store
        .get_task_events(&id, 200)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// List log entries for a specific task.
#[utoipa::path(
    get,
    path = "/api/tasks/{id}/logs",
    tag = "tasks",
    params(("id" = String, Path, description = "Task ID")),
    responses(
        (status = 200, description = "List of log entries for this task", body = Vec<crate::store::LogEntry>),
        (status = 500, description = "Internal server error")
    )
)]
async fn list_task_logs(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<crate::store::LogEntry>>, (StatusCode, String)> {
    state
        .store
        .get_task_logs(&id, 500)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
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

#[derive(Deserialize, utoipa::ToSchema)]
struct CreateKnowledgeBody {
    /// The knowledge content to store.
    content: String,
    /// Source identifier (e.g. file path, URL).
    source: String,
    /// Optional tags for categorization.
    tags: Option<Vec<String>>,
    /// Agent that produced this knowledge.
    agent_id: Option<String>,
    /// Role context (e.g. "assistant", "user").
    role: Option<String>,
    /// Project this knowledge belongs to.
    project_id: Option<String>,
    /// Task this knowledge was generated from.
    task_id: Option<String>,
    kind: Option<String>,
}

/// List knowledge chunks, optionally filtered by tag.
#[utoipa::path(
    get,
    path = "/api/knowledge",
    tag = "knowledge",
    params(
        ("tag" = Option<String>, Query, description = "Filter by tag"),
        ("limit" = Option<usize>, Query, description = "Maximum results (default 50)")
    ),
    responses(
        (status = 200, description = "List of knowledge chunks", body = Vec<crate::store::KnowledgeChunk>),
        (status = 500, description = "Internal server error")
    )
)]
async fn list_knowledge(
    State(state): State<AppState>,
    Query(q): Query<KnowledgeListQuery>,
) -> Result<Json<Vec<crate::store::KnowledgeChunk>>, (StatusCode, String)> {
    state
        .store
        .list_knowledge(q.tag.as_deref(), q.limit.unwrap_or(50))
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Store a new knowledge chunk.
#[utoipa::path(
    post,
    path = "/api/knowledge",
    tag = "knowledge",
    request_body = CreateKnowledgeBody,
    responses(
        (status = 201, description = "Knowledge chunk created"),
        (status = 500, description = "Internal server error")
    )
)]
async fn create_knowledge(
    State(state): State<AppState>,
    Json(body): Json<CreateKnowledgeBody>,
) -> Result<StatusCode, (StatusCode, String)> {
    let tags: Vec<&str> = body
        .tags
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|s| s.as_str())
        .collect();
    let mut ki = crate::store::KnowledgeInput::new(&body.content, &body.source).tags(&tags);
    if let Some(ref a) = body.agent_id {
        ki = ki.agent(a);
    }
    if let Some(ref r) = body.role {
        ki = ki.role(r);
    }
    if let Some(ref p) = body.project_id {
        ki = ki.project(p);
    }
    if let Some(ref t) = body.task_id {
        ki = ki.task(t);
    }
    if let Some(ref k) = body.kind {
        ki = ki.kind(k);
    }
    state
        .store
        .store_knowledge(&ki)
        .await
        .map(|_| StatusCode::CREATED)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Search knowledge chunks by keyword.
#[utoipa::path(
    get,
    path = "/api/knowledge/search",
    tag = "knowledge",
    params(
        ("q" = String, Query, description = "Search query string"),
        ("limit" = Option<usize>, Query, description = "Maximum results (default 5)")
    ),
    responses(
        (status = 200, description = "Matching knowledge chunks", body = Vec<crate::store::KnowledgeChunk>),
        (status = 500, description = "Internal server error")
    )
)]
async fn search_knowledge(
    State(state): State<AppState>,
    Query(q): Query<KnowledgeQuery>,
) -> Result<Json<Vec<crate::store::KnowledgeChunk>>, (StatusCode, String)> {
    state
        .store
        .search_knowledge(&q.q, q.limit.unwrap_or(5))
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

#[derive(Deserialize)]
struct SemanticQuery {
    q: String,
    limit: Option<usize>,
}

/// Semantic search — embeds the query via Ollama/OpenAI, then finds similar chunks.
/// Falls back to keyword search if embedding fails or no vectors stored.
#[utoipa::path(
    get,
    path = "/api/knowledge/semantic",
    tag = "knowledge",
    params(
        ("q" = String, Query, description = "Natural language query for semantic search"),
        ("limit" = Option<usize>, Query, description = "Maximum results (default 10)")
    ),
    responses(
        (status = 200, description = "Semantically similar knowledge chunks", body = Vec<crate::store::KnowledgeChunk>),
        (status = 500, description = "Internal server error")
    )
)]
async fn semantic_search(
    State(state): State<AppState>,
    Query(q): Query<SemanticQuery>,
) -> Result<Json<Vec<crate::store::KnowledgeChunk>>, (StatusCode, String)> {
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
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

            // If vector search returned results, use them; otherwise fall back
            if results.is_empty() {
                state
                    .store
                    .search_knowledge(&q.q, limit)
                    .await
                    .map(Json)
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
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
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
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
        && resp.status().is_success()
        && let Ok(body) = resp.json::<serde_json::Value>().await
        && let Some(arr) = body.get("embedding").and_then(|e| e.as_array())
    {
        let vec: Vec<f32> = arr
            .iter()
            .filter_map(|v| v.as_f64().map(|f| f as f32))
            .collect();
        if !vec.is_empty() {
            return Some(vec);
        }
    }

    // Fallback to OpenAI
    if !openai_key.is_empty()
        && let Ok(resp) = client
            .post("https://api.openai.com/v1/embeddings")
            .header("Authorization", format!("Bearer {openai_key}"))
            .json(&serde_json::json!({
                "model": "text-embedding-3-small",
                "input": text,
            }))
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .await
        && resp.status().is_success()
        && let Ok(body) = resp.json::<serde_json::Value>().await
        && let Some(arr) = body.pointer("/data/0/embedding").and_then(|e| e.as_array())
    {
        let vec: Vec<f32> = arr
            .iter()
            .filter_map(|v| v.as_f64().map(|f| f as f32))
            .collect();
        if !vec.is_empty() {
            return Some(vec);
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

#[derive(Serialize, utoipa::ToSchema)]
struct BrowseResponse {
    /// Knowledge chunks matching the filters.
    items: Vec<crate::store::KnowledgeChunk>,
    /// Total number of matching items (for pagination).
    total: usize,
}

/// Browse knowledge chunks with filters and pagination.
#[utoipa::path(
    get,
    path = "/api/knowledge/browse",
    tag = "knowledge",
    params(
        ("agent_id" = Option<String>, Query, description = "Filter by agent ID"),
        ("role" = Option<String>, Query, description = "Filter by role"),
        ("tag" = Option<String>, Query, description = "Filter by tag"),
        ("limit" = Option<usize>, Query, description = "Page size (default 20)"),
        ("offset" = Option<usize>, Query, description = "Offset for pagination (default 0)")
    ),
    responses(
        (status = 200, description = "Paginated knowledge chunks", body = BrowseResponse),
        (status = 500, description = "Internal server error")
    )
)]
async fn browse_knowledge(
    State(state): State<AppState>,
    Query(q): Query<BrowseQuery>,
) -> Result<Json<BrowseResponse>, (StatusCode, String)> {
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
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(BrowseResponse { items, total }))
}

/// Delete a knowledge chunk by ID.
#[utoipa::path(
    delete,
    path = "/api/knowledge/{id}",
    tag = "knowledge",
    params(("id" = String, Path, description = "Knowledge chunk ID")),
    responses(
        (status = 204, description = "Knowledge chunk deleted"),
        (status = 500, description = "Internal server error")
    )
)]
async fn delete_knowledge(
    State(state): State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    state
        .store
        .delete_knowledge(&id)
        .await
        .map(|_| StatusCode::NO_CONTENT)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Get aggregate system statistics (task counts, event counts, knowledge count).
#[utoipa::path(
    get,
    path = "/api/stats",
    tag = "system",
    responses(
        (status = 200, description = "System statistics", body = crate::store::Stats),
        (status = 500, description = "Internal server error")
    )
)]
async fn stats(
    State(state): State<AppState>,
) -> Result<Json<crate::store::Stats>, (StatusCode, String)> {
    state
        .store
        .get_stats()
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Health check endpoint — always returns 200 OK.
#[utoipa::path(
    get,
    path = "/api/health",
    tag = "system",
    responses(
        (status = 200, description = "Service is healthy", body = HealthResponse)
    )
)]
async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({"status": "ok"}))
}

/// Deep health check — verifies SurrealDB and NATS connectivity and reports uptime.
#[utoipa::path(
    get,
    path = "/api/health/deep",
    tag = "system",
    responses(
        (status = 200, description = "All services healthy", body = DeepHealthResponse),
        (status = 503, description = "One or more services degraded", body = DeepHealthResponse)
    )
)]
async fn health_deep(State(state): State<AppState>) -> (StatusCode, Json<DeepHealthResponse>) {
    let uptime_seconds = state.started_at.elapsed().as_secs();

    // Check SurrealDB
    let surrealdb_check = match state.store.ping().await {
        Ok(()) => ServiceCheck {
            status: "ok".into(),
            error: None,
        },
        Err(e) => ServiceCheck {
            status: "error".into(),
            error: Some(e.to_string()),
        },
    };

    // Check NATS
    let nats_check = match &state.nats_url {
        Some(url) => match crate::nats::connect(url).await {
            Ok(client) => {
                // Publish+subscribe round-trip test
                let subject = "health.ping";
                match client.subscribe(subject).await {
                    Ok(mut sub) => match client.publish(subject, "pong".into()).await {
                        Ok(()) => match client.flush().await {
                            Ok(()) => {
                                match tokio::time::timeout(
                                    std::time::Duration::from_secs(3),
                                    sub.next(),
                                )
                                .await
                                {
                                    Ok(Some(_)) => ServiceCheck {
                                        status: "ok".into(),
                                        error: None,
                                    },
                                    Ok(None) => ServiceCheck {
                                        status: "error".into(),
                                        error: Some("subscription ended unexpectedly".into()),
                                    },
                                    Err(_) => ServiceCheck {
                                        status: "error".into(),
                                        error: Some(
                                            "publish+subscribe round-trip timed out".into(),
                                        ),
                                    },
                                }
                            }
                            Err(e) => ServiceCheck {
                                status: "error".into(),
                                error: Some(format!("NATS flush failed: {e}")),
                            },
                        },
                        Err(e) => ServiceCheck {
                            status: "error".into(),
                            error: Some(format!("NATS publish failed: {e}")),
                        },
                    },
                    Err(e) => ServiceCheck {
                        status: "error".into(),
                        error: Some(format!("NATS subscribe failed: {e}")),
                    },
                }
            }
            Err(e) => ServiceCheck {
                status: "error".into(),
                error: Some(format!("NATS connect failed: {e}")),
            },
        },
        None => ServiceCheck {
            status: "unconfigured".into(),
            error: None,
        },
    };

    let all_ok = surrealdb_check.status == "ok"
        && (nats_check.status == "ok" || nats_check.status == "unconfigured");

    let status_code = if all_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    let resp = DeepHealthResponse {
        status: if all_ok {
            "ok".into()
        } else {
            "degraded".into()
        },
        uptime_seconds,
        services: DeepHealthServices {
            surrealdb: surrealdb_check,
            nats: nats_check,
        },
    };

    (status_code, Json(resp))
}

/// Get cluster information — nodes, resource capacity, running agents, and schedulable slots.
#[utoipa::path(
    get,
    path = "/api/cluster",
    tag = "system",
    responses(
        (status = 200, description = "Cluster information", body = crate::cluster::ClusterInfo),
        (status = 500, description = "Internal server error")
    )
)]
async fn cluster_info(
    State(state): State<AppState>,
) -> Result<Json<crate::cluster::ClusterInfo>, (StatusCode, String)> {
    let info = if state.backend == "k8s" {
        #[cfg(feature = "k8s")]
        {
            crate::cluster::get_cluster_info_k8s().await
        }
        #[cfg(not(feature = "k8s"))]
        {
            Err(anyhow::anyhow!("K8s support not compiled"))
        }
    } else {
        #[cfg(feature = "docker")]
        {
            crate::cluster::get_cluster_info_docker().await
        }
        #[cfg(not(feature = "docker"))]
        {
            Err(anyhow::anyhow!("Docker support not compiled"))
        }
    };
    info.map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

// ── Resource metrics ─────────────────────────────────────────────────────────

/// Get current system and per-agent resource metrics (CPU, memory).
#[utoipa::path(
    get,
    path = "/api/metrics",
    tag = "system",
    responses(
        (status = 200, description = "Resource metrics snapshot", body = crate::resources::MetricsSnapshot),
        (status = 503, description = "Resource monitor not enabled or no data available yet")
    )
)]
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

// ── Prometheus metrics ───────────────────────────────────────────────────────

/// Prometheus-compatible `/metrics` endpoint that returns metrics in text format.
async fn prometheus_metrics(State(state): State<AppState>) -> impl IntoResponse {
    // Build a default (no-op) monitor when the real one is not configured so we
    // can still emit task-level metrics.
    let default_monitor;
    let monitor = match state.resource_monitor.as_ref() {
        Some(m) => m,
        None => {
            default_monitor = ResourceMonitor::new();
            &default_monitor
        }
    };

    let body = crate::metrics::render_metrics(&state.store, monitor).await;

    (
        StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
}

// ── Alerts ───────────────────────────────────────────────────────────────────

/// List recent fired alerts from the in-memory ring buffer.
async fn list_alerts(
    State(state): State<AppState>,
) -> Result<Json<Vec<crate::alerting::Alert>>, (StatusCode, String)> {
    let engine = state.alert_engine.as_ref().ok_or((
        StatusCode::SERVICE_UNAVAILABLE,
        "Alert engine not enabled".to_string(),
    ))?;
    Ok(Json(engine.recent_alerts().await))
}

// ── Agent kill ───────────────────────────────────────────────────────────────

/// Kill an agent — fails all its active tasks and broadcasts a killed status event.
#[utoipa::path(
    post,
    path = "/api/agents/{id}/kill",
    tag = "agents",
    params(("id" = String, Path, description = "Agent ID to kill")),
    responses(
        (status = 200, description = "Agent killed", body = KillAgentResponse),
        (status = 500, description = "Internal server error")
    )
)]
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
            && let Some(ref id) = task.id
        {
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
