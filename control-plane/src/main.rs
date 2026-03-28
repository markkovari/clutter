mod broadcast;
mod cluster;
mod conflicts;
mod dashboard;
mod docker;
mod events;
mod k8s;
mod nats;
mod pr;
mod resources;
mod scaler;
mod state;
mod store;
mod tasks;

use anyhow::Result;
use bollard::container::WaitContainerOptions;
use clap::{Parser, Subcommand};
use futures_util::StreamExt as _;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tracing::{error, info, warn};

use crate::broadcast::{Broadcaster, new_broadcaster};
use crate::conflicts::ConflictTracker;
use crate::docker::AgentContainer;
use crate::state::{AgentStatus, StepStatus};
use crate::store::EventStore;
use crate::tasks::{Task, TaskStatus};

#[derive(Parser)]
#[command(name = "clutter", about = "Parallel Agent Orchestration Control Plane")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run a single agent container and monitor its progress (Phase 1/2)
    Run {
        /// Docker image to use for the agent container
        #[arg(long, default_value = "clutter-agent:latest")]
        image: String,

        /// Git repository URL for the agent to clone
        #[arg(long)]
        repo: String,

        /// Container name
        #[arg(long, default_value = "clutter-agent-1")]
        name: String,

        /// Poll interval in seconds
        #[arg(long, default_value = "2")]
        poll_interval: u64,

        /// Volume mounts (host:container format, can be repeated)
        #[arg(long, short = 'v')]
        volume: Vec<String>,

        /// NATS server URL (enables event streaming)
        #[arg(long, env = "NATS_URL")]
        nats_url: Option<String>,

        /// SurrealDB URL (enables event persistence)
        #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
        surreal_url: String,

        /// SurrealDB user
        #[arg(long, env = "SURREAL_USER", default_value = "root")]
        surreal_user: String,

        /// SurrealDB password
        #[arg(long, env = "SURREAL_PASS", default_value = "root")]
        surreal_pass: String,
    },

    /// Phase 3: Run multiple agents pulling from a shared task queue
    Swarm {
        /// Docker image for agent containers
        #[arg(long, default_value = "clutter-agent:latest")]
        image: String,

        /// Git repository URL agents will clone
        #[arg(long)]
        repo: String,

        /// Number of parallel agents to run
        #[arg(long, default_value = "3")]
        agents: usize,

        /// Poll interval in seconds
        #[arg(long, default_value = "2")]
        poll_interval: u64,

        /// Shared volume mounts for build cache (host:container, repeatable)
        #[arg(long, short = 'v')]
        volume: Vec<String>,

        /// NATS server URL
        #[arg(long, env = "NATS_URL", default_value = "nats://localhost:4222")]
        nats_url: String,

        /// SurrealDB URL
        #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
        surreal_url: String,

        #[arg(long, env = "SURREAL_USER", default_value = "root")]
        surreal_user: String,

        #[arg(long, env = "SURREAL_PASS", default_value = "root")]
        surreal_pass: String,

        /// GitHub base branch for PRs (empty disables PR creation)
        #[arg(long, default_value = "main")]
        base_branch: String,

        /// Phase 4: CPU usage ceiling (0–100). Swarm won't spawn agents above this.
        #[arg(long, default_value = "80")]
        max_cpu_pct: u64,

        /// Container backend: "docker" (default) or "k8s"
        #[arg(long, default_value = "docker", env = "AGENT_BACKEND")]
        backend: String,

        /// Minutes before a claimed/in_progress task is considered stuck and requeued (0 = disabled)
        #[arg(long, default_value = "60", env = "TASK_TIMEOUT_MINS")]
        task_timeout_mins: u64,
    },

    /// Query stored events (Phase 2)
    Query {
        #[command(subcommand)]
        query: QueryCommands,

        #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
        surreal_url: String,

        #[arg(long, env = "SURREAL_USER", default_value = "root")]
        surreal_user: String,

        #[arg(long, env = "SURREAL_PASS", default_value = "root")]
        surreal_pass: String,
    },

    /// Phase 3: Manage the task queue
    Tasks {
        #[command(subcommand)]
        task_cmd: TaskCommands,

        #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
        surreal_url: String,

        #[arg(long, env = "SURREAL_USER", default_value = "root")]
        surreal_user: String,

        #[arg(long, env = "SURREAL_PASS", default_value = "root")]
        surreal_pass: String,
    },

    /// Start the dashboard API server (optionally with an embedded agent pool)
    Serve {
        /// Port for the HTTP API
        #[arg(long, default_value = "3001")]
        port: u16,

        #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
        surreal_url: String,

        #[arg(long, env = "SURREAL_USER", default_value = "root")]
        surreal_user: String,

        #[arg(long, env = "SURREAL_PASS", default_value = "root")]
        surreal_pass: String,

        /// NATS URL to subscribe for live pipeline events (optional)
        #[arg(long, env = "NATS_URL")]
        nats_url: Option<String>,

        /// Number of parallel agent workers (fixed pool, no auto-scaling).
        /// Set to 0 to use auto-scaling instead (see --min-agents/--max-agents).
        #[arg(long, env = "AGENT_POOL_SIZE", default_value = "0")]
        agents: usize,

        /// Minimum agents for auto-scaler (0 = scale to zero when idle)
        #[arg(long, env = "MIN_AGENTS", default_value = "0")]
        min_agents: usize,

        /// Maximum agents for auto-scaler (0 = auto-scaling disabled)
        #[arg(long, env = "MAX_AGENTS", default_value = "0")]
        max_agents: usize,

        /// Docker image for agent containers (required when --agents > 0)
        #[arg(long, env = "AGENT_IMAGE", default_value = "clutter-agent:latest")]
        image: String,

        /// Shared volume mounts passed to every agent container (host:container, repeatable)
        #[arg(long, short = 'v')]
        volume: Vec<String>,

        /// Default repo URL for tasks that don't carry their own (optional)
        #[arg(long, env = "DEFAULT_REPO_URL", default_value = "")]
        default_repo: String,

        /// GitHub base branch for PRs
        #[arg(long, default_value = "main")]
        base_branch: String,

        /// CPU usage ceiling (0-100); agents pause above this threshold
        #[arg(long, default_value = "80")]
        max_cpu_pct: u64,

        /// Container backend: "docker" (default) or "k8s"
        #[arg(long, default_value = "docker", env = "AGENT_BACKEND")]
        backend: String,

        /// Minutes before a claimed/in_progress task is considered stuck and requeued (0 = disabled)
        #[arg(long, default_value = "60", env = "TASK_TIMEOUT_MINS")]
        task_timeout_mins: u64,

        /// Unique instance ID for multi-instance deployments (defaults to hostname)
        #[arg(long, env = "INSTANCE_ID")]
        instance_id: Option<String>,

        /// Maximum wall-clock minutes per task before the agent is killed (0 = unlimited)
        #[arg(long, default_value = "15", env = "TASK_FUEL_MINS")]
        task_fuel_mins: u64,
    },

    /// Phase 3: Query the knowledge layer
    Knowledge {
        #[command(subcommand)]
        knowledge_cmd: KnowledgeCommands,

        #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
        surreal_url: String,

        #[arg(long, env = "SURREAL_USER", default_value = "root")]
        surreal_user: String,

        #[arg(long, env = "SURREAL_PASS", default_value = "root")]
        surreal_pass: String,
    },
}

#[derive(Subcommand)]
enum QueryCommands {
    Status {
        #[arg(long, default_value = "agent-1")]
        agent: String,
        #[arg(long, default_value = "10")]
        limit: usize,
    },
    Failures {
        #[arg(long, default_value = "24")]
        hours: u64,
    },
    All {
        #[arg(long, default_value = "50")]
        limit: usize,
    },
}

#[derive(Subcommand)]
enum TaskCommands {
    /// Add a new task to the queue
    Add {
        /// Task description
        description: String,
    },
    /// List all tasks (optionally filter by status)
    List {
        /// Filter: open | claimed | in_progress | done | failed
        #[arg(long)]
        status: Option<String>,
    },
}

#[derive(Subcommand)]
enum KnowledgeCommands {
    /// Search the knowledge layer
    Search {
        query: String,
        #[arg(long, default_value = "5")]
        limit: usize,
    },
    /// Store a knowledge chunk manually
    Store {
        content: String,
        #[arg(long, default_value = "manual")]
        source: String,
        #[arg(long)]
        tag: Vec<String>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let cli = Cli::parse();

    match cli.command {
        // ── Phase 1/2: single agent run ───────────────────────────────────────
        Commands::Run {
            image,
            repo,
            name,
            poll_interval,
            volume,
            nats_url,
            surreal_url,
            surreal_user,
            surreal_pass,
        } => {
            if let Some(ref nats_url) = nats_url {
                let store = EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await?;
                let nats_url = nats_url.clone();
                tokio::spawn(async move {
                    if let Err(e) = crate::nats::subscribe_and_store(&nats_url, store).await {
                        error!("NATS subscriber error: {e}");
                    }
                });
            }

            let mut env_extra = Vec::new();
            if let Some(ref nats_url) = nats_url {
                env_extra.push(format!("NATS_URL={nats_url}"));
            }

            info!(image = %image, repo = %repo, "Starting agent");
            let container =
                AgentContainer::start(&image, &repo, &name, &volume, &env_extra).await?;
            let result = poll_loop(&container, Duration::from_secs(poll_interval)).await;
            if let Err(e) = container.cleanup().await {
                warn!("Cleanup failed: {e}");
            }
            result
        }

        // ── Phase 3/4: swarm ──────────────────────────────────────────────────
        Commands::Swarm {
            image,
            repo,
            agents: agent_count,
            poll_interval,
            volume,
            nats_url,
            surreal_url,
            surreal_user,
            surreal_pass,
            base_branch,
            max_cpu_pct,
            backend,
            task_timeout_mins,
        } => {
            let store =
                Arc::new(EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await?);

            // Start NATS subscriber
            {
                let store_clone = Arc::clone(&store);
                let nats_url_clone = nats_url.clone();
                tokio::spawn(async move {
                    // We need an owned EventStore — clone not feasible without Arc<Mutex<>>
                    // so create a second connection for the subscriber
                    if let Ok(sub_store) =
                        EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await
                    {
                        let _ = store_clone; // keep borrow alive
                        if let Err(e) =
                            crate::nats::subscribe_and_store(&nats_url_clone, sub_store).await
                        {
                            error!("NATS subscriber error: {e}");
                        }
                    }
                });
            }

            let broadcaster = new_broadcaster();
            let conflict_tracker = Arc::new(Mutex::new(ConflictTracker::new()));
            let poll = Duration::from_secs(poll_interval);
            let volumes = Arc::new(volume);
            let image = Arc::new(image);
            let repo = Arc::new(repo);
            let nats_url = Arc::new(nats_url);
            let base_branch = Arc::new(base_branch);
            let backend = Arc::new(backend);
            // Swarm mode has no HTTP server; control_plane_url stays empty
            let control_plane_url = Arc::new(String::new());

            info!(agents = agent_count, backend = %backend, "Starting swarm");

            // Background watchdog: requeue tasks that have been stuck for too long
            if task_timeout_mins > 0 {
                let watchdog_store = Arc::clone(&store);
                tokio::spawn(async move {
                    let mut interval = tokio::time::interval(Duration::from_secs(60));
                    loop {
                        interval.tick().await;
                        match watchdog_store.requeue_stale_tasks(task_timeout_mins).await {
                            Ok(ids) if !ids.is_empty() => {
                                warn!(
                                    count = ids.len(),
                                    ?ids,
                                    "Requeued stale tasks (timeout={task_timeout_mins}m)"
                                );
                            }
                            Err(e) => error!("Watchdog requeue error: {e}"),
                            _ => {}
                        }
                    }
                });
            }

            // Resource monitor for swarm mode
            let resource_monitor = crate::resources::ResourceMonitor::new();
            let metrics_backend = if backend.as_str() == "k8s" {
                match kube::Client::try_default().await {
                    Ok(client) => crate::resources::MetricsBackend::Kubernetes(client),
                    Err(_) => match bollard::Docker::connect_with_local_defaults() {
                        Ok(d) => crate::resources::MetricsBackend::Docker(d),
                        Err(_) => crate::resources::MetricsBackend::None,
                    },
                }
            } else {
                match bollard::Docker::connect_with_local_defaults() {
                    Ok(d) => crate::resources::MetricsBackend::Docker(d),
                    Err(_) => crate::resources::MetricsBackend::None,
                }
            };
            resource_monitor.spawn_collector(
                Duration::from_secs(5),
                broadcaster.clone(),
                metrics_backend,
            );

            // Spawn up to `agent_count` workers; each worker loops claiming tasks
            let mut handles = Vec::new();
            for idx in 0..agent_count {
                let store = Arc::clone(&store);
                let tracker = Arc::clone(&conflict_tracker);
                let volumes = Arc::clone(&volumes);
                let image = Arc::clone(&image);
                let repo = Arc::clone(&repo);
                let nats_url = Arc::clone(&nats_url);
                let base_branch = Arc::clone(&base_branch);
                let backend = Arc::clone(&backend);
                let control_plane_url = Arc::clone(&control_plane_url);
                let broadcaster = broadcaster.clone();
                let monitor = resource_monitor.clone();

                let handle = tokio::spawn(async move {
                    let agent_id = format!("agent-{}", idx + 1);
                    agent_worker(
                        &agent_id,
                        &image,
                        &repo,
                        &volumes,
                        &nats_url,
                        &base_branch,
                        &backend,
                        &control_plane_url,
                        store,
                        tracker,
                        broadcaster,
                        poll,
                        max_cpu_pct,
                        monitor,
                    )
                    .await;
                });
                handles.push(handle);
            }

            for h in handles {
                let _ = h.await;
            }

            info!("Swarm completed — all agents finished");
            Ok(())
        }

        // ── Phase 2: event queries ────────────────────────────────────────────
        Commands::Query {
            query,
            surreal_url,
            surreal_user,
            surreal_pass,
        } => {
            let store = EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await?;

            match query {
                QueryCommands::Status { agent, limit } => {
                    let events = store.get_agent_events(&agent, limit).await?;
                    if events.is_empty() {
                        println!("No events found for agent '{agent}'");
                    } else {
                        println!("Events for agent '{agent}' (most recent first):");
                        for event in &events {
                            let err = event
                                .error
                                .as_deref()
                                .map(|e| format!(" -- {e}"))
                                .unwrap_or_default();
                            println!(
                                "  [{status}] {stage} @ {ts}{err}",
                                status = event.status,
                                stage = event.stage,
                                ts = event.timestamp.format("%H:%M:%S"),
                            );
                        }
                    }
                }

                QueryCommands::Failures { hours } => {
                    let events = store.get_recent_failures(hours).await?;
                    if events.is_empty() {
                        println!("No failures in the last {hours}h");
                    } else {
                        println!("Failures in the last {hours}h:");
                        for event in &events {
                            let err = event
                                .error
                                .as_deref()
                                .map(|e| format!(" -- {e}"))
                                .unwrap_or_default();
                            println!(
                                "  [{agent}] {stage} @ {ts}{err}",
                                agent = event.agent_id,
                                stage = event.stage,
                                ts = event.timestamp.format("%H:%M:%S"),
                            );
                        }
                    }
                }

                QueryCommands::All { limit } => {
                    let events = store.get_all_events(limit).await?;
                    if events.is_empty() {
                        println!("No events found");
                    } else {
                        for event in &events {
                            let err = event
                                .error
                                .as_deref()
                                .map(|e| format!(" -- {e}"))
                                .unwrap_or_default();
                            println!(
                                "[{agent}] [{status}] {stage} @ {ts}{err}",
                                agent = event.agent_id,
                                status = event.status,
                                stage = event.stage,
                                ts = event.timestamp.format("%H:%M:%S"),
                            );
                        }
                    }
                }
            }
            Ok(())
        }

        // ── Dashboard server (+ optional embedded agent pool) ─────────────────
        Commands::Serve {
            port,
            surreal_url,
            surreal_user,
            surreal_pass,
            nats_url,
            agents: agent_count,
            min_agents,
            max_agents,
            image,
            volume,
            default_repo,
            base_branch,
            max_cpu_pct,
            backend,
            task_timeout_mins,
            instance_id,
            task_fuel_mins,
        } => {
            // Resolve instance ID (defaults to hostname)
            let instance_id = instance_id.unwrap_or_else(|| {
                std::process::Command::new("hostname")
                    .output()
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_else(|| "default".into())
            });
            info!(instance_id = %instance_id, "Instance starting");

            // Clean up orphaned agent containers from previous runs
            if backend == "docker" {
                cleanup_orphaned_containers(&instance_id).await;
            }

            let store =
                Arc::new(EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await?);
            let broadcaster = new_broadcaster();

            // NATS subscriber — fan events out over WebSocket
            if let Some(ref nurl) = nats_url {
                let nurl = nurl.clone();
                let su = surreal_url.clone();
                let suser = surreal_user.clone();
                let spass = surreal_pass.clone();
                let bc = broadcaster.clone();
                tokio::spawn(async move {
                    if let Ok(sub_store) = EventStore::connect(&su, &suser, &spass).await {
                        if let Err(e) =
                            crate::nats::subscribe_store_and_broadcast(&nurl, sub_store, bc).await
                        {
                            error!("NATS subscriber error: {e}");
                        }
                    }
                });
            }

            // Background watchdog: requeue tasks stuck in claimed/in_progress
            if task_timeout_mins > 0 {
                let watchdog_store = Arc::clone(&store);
                tokio::spawn(async move {
                    let mut interval = tokio::time::interval(Duration::from_secs(60));
                    loop {
                        interval.tick().await;
                        match watchdog_store.requeue_stale_tasks(task_timeout_mins).await {
                            Ok(ids) if !ids.is_empty() => {
                                warn!(
                                    count = ids.len(),
                                    ?ids,
                                    "Requeued stale tasks (timeout={task_timeout_mins}m)"
                                );
                            }
                            Err(e) => error!("Watchdog requeue error: {e}"),
                            _ => {}
                        }
                    }
                });
            }

            // The URL agents will use to write back knowledge/task updates.
            // Constructed from the bound port so agents always reach this process.
            let self_url = Arc::new(format!("http://127.0.0.1:{port}"));

            // Resource monitor — K8s metrics when backend=k8s, Docker stats otherwise
            let resource_monitor = crate::resources::ResourceMonitor::new();
            let metrics_backend = if backend.as_str() == "k8s" {
                match kube::Client::try_default().await {
                    Ok(client) => crate::resources::MetricsBackend::Kubernetes(client),
                    Err(_) => match bollard::Docker::connect_with_local_defaults() {
                        Ok(d) => crate::resources::MetricsBackend::Docker(d),
                        Err(_) => crate::resources::MetricsBackend::None,
                    },
                }
            } else {
                match bollard::Docker::connect_with_local_defaults() {
                    Ok(d) => crate::resources::MetricsBackend::Docker(d),
                    Err(_) => crate::resources::MetricsBackend::None,
                }
            };
            resource_monitor.spawn_collector(
                Duration::from_secs(5),
                broadcaster.clone(),
                metrics_backend,
            );

            // Save backend string for the serve call (before it moves into Arc)
            let backend_for_serve = backend.clone();

            // Clone values for auto-scaler before they move into Arc for fixed pool
            let image_for_scaler = image.clone();
            let default_repo_for_scaler = default_repo.clone();
            let volumes_for_scaler = volume.clone();
            let base_branch_for_scaler = base_branch.clone();

            // Embedded agent pool — spawn workers that claim tasks and run containers
            if agent_count > 0 {
                info!(agents = agent_count, image = %image, backend = %backend, "Starting embedded agent pool");
                let conflict_tracker = Arc::new(Mutex::new(ConflictTracker::new()));
                let volumes = Arc::new(volume);
                let image = Arc::new(image);
                let nats_url_pool = Arc::new(
                    nats_url
                        .clone()
                        .unwrap_or_else(|| "nats://localhost:4222".to_string()),
                );
                let base_branch = Arc::new(base_branch);
                let default_repo = Arc::new(default_repo);
                let backend = Arc::new(backend);

                for idx in 0..agent_count {
                    let store = Arc::clone(&store);
                    let tracker = Arc::clone(&conflict_tracker);
                    let volumes = Arc::clone(&volumes);
                    let image = Arc::clone(&image);
                    let nats_url_pool = Arc::clone(&nats_url_pool);
                    let base_branch = Arc::clone(&base_branch);
                    let default_repo = Arc::clone(&default_repo);
                    let backend = Arc::clone(&backend);
                    let self_url = Arc::clone(&self_url);
                    let broadcaster = broadcaster.clone();
                    let monitor = resource_monitor.clone();

                    tokio::spawn(async move {
                        let agent_id = format!("agent-{}", idx + 1);
                        agent_worker(
                            &agent_id,
                            &image,
                            &default_repo,
                            &volumes,
                            &nats_url_pool,
                            &base_branch,
                            &backend,
                            &self_url,
                            store,
                            tracker,
                            broadcaster,
                            Duration::from_secs(2),
                            max_cpu_pct,
                            monitor,
                        )
                        .await;
                    });
                }
            }

            // Auto-scaler — if max_agents > 0 and agent_count == 0, use dynamic scaling
            if max_agents > 0 && agent_count == 0 {
                let scaler_config = scaler::ScalerConfig {
                    min_agents,
                    max_agents,
                    image: image_for_scaler,
                    backend: backend_for_serve.clone(),
                    default_repo: default_repo_for_scaler,
                    volumes: volumes_for_scaler,
                    nats_url: nats_url
                        .clone()
                        .unwrap_or_else(|| "nats://localhost:4222".into()),
                    base_branch: base_branch_for_scaler,
                    control_plane_url: format!("http://127.0.0.1:{port}"),
                    max_cpu_pct,
                    poll_interval: Duration::from_secs(10),
                    instance_id: instance_id.clone(),
                    task_fuel_mins,
                };

                let pool = scaler::AgentPool::new(
                    scaler_config,
                    Arc::clone(&store),
                    broadcaster.clone(),
                    resource_monitor.clone(),
                );
                tokio::spawn(pool.run_scaler());
                info!(min = min_agents, max = max_agents, "Auto-scaler enabled");
            }

            dashboard::serve_with_backend(
                store,
                broadcaster,
                port,
                nats_url,
                Some(resource_monitor),
                backend_for_serve,
            )
            .await
        }

        // ── Phase 3: task queue management ────────────────────────────────────
        Commands::Tasks {
            task_cmd,
            surreal_url,
            surreal_user,
            surreal_pass,
        } => {
            let store = EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await?;

            match task_cmd {
                TaskCommands::Add { description } => {
                    let task = Task::new(&description);
                    let id = store.create_task(&task).await?;
                    println!("Task created: {id}");
                    println!("  {description}");
                }

                TaskCommands::List { status } => {
                    let filter = status.as_deref().and_then(|s| match s {
                        "open" => Some(TaskStatus::Open),
                        "claimed" => Some(TaskStatus::Claimed),
                        "in_progress" => Some(TaskStatus::InProgress),
                        "done" => Some(TaskStatus::Done),
                        "failed" => Some(TaskStatus::Failed),
                        _ => None,
                    });

                    let tasks = store.list_tasks(filter.as_ref()).await?;
                    if tasks.is_empty() {
                        println!("No tasks found");
                    } else {
                        println!("{:<12} {:<15} {}", "STATUS", "CLAIMED BY", "DESCRIPTION");
                        println!("{}", "-".repeat(60));
                        for t in &tasks {
                            let claimed = t.claimed_by.as_deref().unwrap_or("-");
                            let pr = t
                                .pr_url
                                .as_deref()
                                .map(|u| format!(" [PR: {u}]"))
                                .unwrap_or_default();
                            println!("{:<12} {:<15} {}{}", t.status, claimed, t.description, pr);
                        }
                    }
                }
            }
            Ok(())
        }

        // ── Phase 3: knowledge layer ──────────────────────────────────────────
        Commands::Knowledge {
            knowledge_cmd,
            surreal_url,
            surreal_user,
            surreal_pass,
        } => {
            let store = EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await?;

            match knowledge_cmd {
                KnowledgeCommands::Search { query, limit } => {
                    let results = store.search_knowledge(&query, limit).await?;
                    if results.is_empty() {
                        println!("No knowledge found for '{query}'");
                    } else {
                        println!("Knowledge results for '{query}':");
                        for chunk in &results {
                            let tags = chunk.tags.join(", ");
                            println!("  [{}] {}", chunk.source, chunk.content);
                            if !tags.is_empty() {
                                println!("    tags: {tags}");
                            }
                        }
                    }
                }

                KnowledgeCommands::Store {
                    content,
                    source,
                    tag,
                } => {
                    let tags: Vec<&str> = tag.iter().map(|s| s.as_str()).collect();
                    store
                        .store_knowledge(&content, &source, &tags, None, None, None, None)
                        .await?;
                    println!("Knowledge stored from source '{source}'");
                }
            }
            Ok(())
        }
    }
}

// ── Phase 1/2 poll loop ───────────────────────────────────────────────────────

async fn poll_loop(container: &AgentContainer, interval: Duration) -> Result<()> {
    let mut last_step_count = 0;

    loop {
        tokio::time::sleep(interval).await;

        let running = container.is_running().await.unwrap_or(false);

        match container.read_state().await {
            Ok(Some(state)) => {
                for step in state.steps.iter().skip(last_step_count) {
                    let icon = match step.status {
                        StepStatus::Success => "+",
                        StepStatus::Failed => "!",
                        StepStatus::Running => ">",
                        StepStatus::Skipped => "-",
                        StepStatus::Pending => ".",
                    };
                    let error_suffix = step
                        .error
                        .as_deref()
                        .map(|e| format!(" -- {e}"))
                        .unwrap_or_default();
                    let duration_suffix = step
                        .duration_secs
                        .map(|d| format!(" ({d:.1}s)"))
                        .unwrap_or_default();
                    println!(
                        "[{icon}] {name} {status}{duration}{error}",
                        name = step.name,
                        status = step.status,
                        duration = duration_suffix,
                        error = error_suffix,
                    );
                }
                last_step_count = state.steps.len();

                if let Some(ref current) = state.current_step {
                    println!("--- status: {} | step: {current}", state.status);
                }

                match state.status {
                    AgentStatus::Done => {
                        info!("Agent completed successfully");
                        return Ok(());
                    }
                    AgentStatus::Failed => {
                        let err_msg = state
                            .steps
                            .iter()
                            .rev()
                            .find(|s| s.status == StepStatus::Failed)
                            .and_then(|s| s.error.as_deref())
                            .unwrap_or("unknown error");
                        error!("Agent failed: {err_msg}");
                        anyhow::bail!(
                            "Agent failed at step: {}",
                            state.current_step.unwrap_or_default()
                        );
                    }
                    AgentStatus::WaitingForInput => {
                        info!(waiting_for = ?state.waiting_for, "Agent is waiting for input");
                    }
                    _ => {}
                }
            }
            Ok(None) => {
                if !running {
                    error!("Container exited before writing state.json");
                    anyhow::bail!("Agent container exited without producing state");
                }
                info!("Waiting for agent to write state.json...");
            }
            Err(e) => {
                warn!("Failed to read state: {e}");
            }
        }

        if !running {
            anyhow::bail!("Agent container exited unexpectedly");
        }
    }
}

// ── Phase 3: swarm worker ─────────────────────────────────────────────────────

async fn agent_worker(
    agent_id: &str,
    image: &str,
    repo: &str,
    volumes: &[String],
    nats_url: &str,
    base_branch: &str,
    backend: &str,
    // URL of this control-plane process, injected into agents as CONTROL_PLANE_URL.
    // Empty string disables the injection (e.g. standalone `swarm` command).
    control_plane_url: &str,
    store: Arc<EventStore>,
    tracker: Arc<Mutex<ConflictTracker>>,
    broadcaster: Broadcaster,
    poll: Duration,
    max_cpu_pct: u64,
    resource_monitor: crate::resources::ResourceMonitor,
) {
    // Connect to NATS for event-driven task dispatch (best-effort; falls back to polling)
    let nats_client = crate::nats::connect(nats_url).await.ok();
    let nats_sub: Option<async_nats::Subscriber> = match &nats_client {
        Some(c) => c.subscribe("tasks.available").await.ok(),
        None => {
            warn!(agent = %agent_id, "Could not connect to NATS — falling back to 3s poll");
            None
        }
    };
    // Wrap in a Mutex so we can call recv in the loop (Subscriber is not Clone)
    let nats_sub = nats_sub.map(|s| tokio::sync::Mutex::new(s));

    loop {
        // Resource-aware scheduling: Fibonacci backoff under CPU or memory pressure
        if let Some(backoff) = resource_monitor.check_pressure(max_cpu_pct, 90).await {
            warn!(
                agent = %agent_id,
                backoff_ms = backoff.as_millis() as u64,
                "Resource pressure — backing off before claiming next task"
            );
            tokio::time::sleep(backoff).await;
            continue;
        }

        // Try to claim the next open task
        let task = match store.claim_task(agent_id).await {
            Ok(Some(t)) => t,
            Ok(None) => {
                // Queue empty — wait for a NATS notification or fall back to 3s poll
                if let Some(ref sub_mutex) = nats_sub {
                    let mut sub = sub_mutex.lock().await;
                    // Wait up to 30s for a notification; timeout → just retry
                    let _ = tokio::time::timeout(Duration::from_secs(30), sub.next()).await;
                } else {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
                continue;
            }
            Err(e) => {
                error!(agent = %agent_id, "Failed to claim task: {e}");
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };

        let task_id = task.id.clone().unwrap_or_else(|| "unknown".to_string());
        // Use the repo embedded in the task; fall back to the swarm-level default.
        let effective_repo = task.repo_url.as_deref().unwrap_or(repo);
        info!(agent = %agent_id, task = %task_id, desc = %task.description, repo = %effective_repo, "Claimed task");

        // Broadcast that agent started a new task
        let _ = broadcaster.send(crate::broadcast::WsEvent::AgentStatus {
            agent_id: agent_id.to_string(),
            status: "claimed".to_string(),
            iteration: 0,
            current_step: Some(task.description.clone()),
        });

        // Mark task in_progress
        if let Err(e) = store.start_task(&task_id, agent_id).await {
            warn!(agent = %agent_id, "Failed to mark task in_progress: {e}");
        }

        // Build branch name: agent-{id}-task-{slug}
        let slug: String = task
            .description
            .to_lowercase()
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .take(40)
            .collect::<String>()
            .trim_matches('-')
            .to_string();
        let branch = format!("{agent_id}/{slug}");

        // Container name must be unique
        let container_name = format!("clutter-{agent_id}-{}", &task_id[..task_id.len().min(8)]);

        // Pass task metadata into the container.
        // Auth is handled via host mounts (no tokens needed):
        //   ~/.claude  → Claude Code session (OAuth, not API key)
        //   ~/.ssh     → SSH key for git clone/push and gh CLI
        // ANTHROPIC_API_KEY is forwarded if explicitly set in the host env
        // (e.g. CI / headless setups without a keychain).
        // Replace localhost with host.docker.internal for URLs passed into containers.
        // On macOS/Windows, containers can't reach host services via localhost.
        let docker_nats = nats_url
            .replace("localhost", "host.docker.internal")
            .replace("127.0.0.1", "host.docker.internal");
        let docker_cp_url = control_plane_url
            .replace("localhost", "host.docker.internal")
            .replace("127.0.0.1", "host.docker.internal");

        let mut env_extra = vec![
            format!("AGENT_ID={agent_id}"),
            format!("TASK_ID={task_id}"),
            format!("TASK_DESCRIPTION={}", task.description),
            format!("REPO_URL={effective_repo}"),
            format!("NATS_URL={docker_nats}"),
            format!("GIT_BRANCH={branch}"),
        ];
        if let Ok(key) = std::env::var("ANTHROPIC_API_KEY") {
            if !key.is_empty() {
                env_extra.push(format!("ANTHROPIC_API_KEY={key}"));
            }
        }
        // Extract GH_TOKEN for all backends (Docker, K8s, native)
        if !env_extra.iter().any(|e| e.starts_with("GH_TOKEN=")) {
            if let Ok(output) = std::process::Command::new("gh")
                .args(["auth", "token"])
                .output()
            {
                let token = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !token.is_empty() && output.status.success() {
                    env_extra.push(format!("GH_TOKEN={token}"));
                }
            }
        }
        if !control_plane_url.is_empty() {
            env_extra.push(format!("CONTROL_PLANE_URL={docker_cp_url}"));
        }

        // Register agent as active (no files yet)
        tracker.lock().await.update(agent_id, vec![]);

        let poll_result = if backend == "native" {
            // ── Native backend: run agent-runner as a host process ────────────
            // Uses the host's Claude CLI auth (OAuth), SSH keys, gh token, etc.
            // No Docker isolation — the agent runs directly on the host.
            use tokio::process::Command as TokioCmd;
            let agent_runner = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("agent-runner")))
                .unwrap_or_else(|| std::path::PathBuf::from("agent-runner"));

            let mut cmd = TokioCmd::new(&agent_runner);
            for kv in &env_extra {
                if let Some((k, v)) = kv.split_once('=') {
                    cmd.env(k, v);
                }
            }
            // Native mode: use localhost URLs directly (no Docker networking)
            cmd.env("NATS_URL", nats_url);
            if !control_plane_url.is_empty() {
                cmd.env("CONTROL_PLANE_URL", control_plane_url);
            }

            info!(agent = %agent_id, task = %task_id, "Starting native agent-runner");
            match cmd.output().await {
                Ok(output) => {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    if !stdout.is_empty() {
                        info!(agent = %agent_id, "stdout: {}", stdout.chars().take(200).collect::<String>());
                    }
                    if output.status.success() {
                        Ok(())
                    } else {
                        Err(anyhow::anyhow!(
                            "Agent failed (exit {}): {}",
                            output.status,
                            stderr.chars().take(500).collect::<String>()
                        ))
                    }
                }
                Err(e) => {
                    error!(agent = %agent_id, "Failed to spawn agent-runner: {e}");
                    Err(e.into())
                }
            }
        } else if backend == "k8s" {
            // ── Kubernetes Job backend ──────────────────────────────────────────
            // Job name must be RFC 1123 (lowercase, max 63 chars, no underscores)
            let job_name = container_name.replace('_', "-").to_lowercase();
            let job_name = if job_name.len() > 63 {
                job_name[..63].to_string()
            } else {
                job_name
            };

            match k8s::AgentJob::start(image, effective_repo, &job_name, &env_extra).await {
                Ok(job) => {
                    // Log streaming happens via NATS (agent.*.logs) — the agent
                    // inside the pod publishes its own logs. We just wait for exit.
                    let result = match job.wait_for_exit().await {
                        Ok(0) => Ok(()),
                        Ok(code) => Err(anyhow::anyhow!("Kubernetes Job exited with code {code}")),
                        Err(e) => Err(e),
                    };
                    if let Err(e) = job.cleanup().await {
                        warn!(agent = %agent_id, "Job cleanup failed: {e}");
                    }
                    result
                }
                Err(e) => {
                    error!(agent = %agent_id, task = %task_id, "Failed to create Kubernetes Job: {e}");
                    let _ = store.fail_task(&task_id, &e.to_string()).await;
                    tracker.lock().await.remove(agent_id);
                    continue;
                }
            }
        } else {
            // ── Docker backend (default) ────────────────────────────────────────
            let container = match AgentContainer::start(
                image,
                effective_repo,
                &container_name,
                volumes,
                &env_extra,
            )
            .await
            {
                Ok(c) => c,
                Err(e) => {
                    error!(agent = %agent_id, task = %task_id, "Failed to start container: {e}");
                    let _ = store.fail_task(&task_id, &e.to_string()).await;
                    tracker.lock().await.remove(agent_id);
                    continue;
                }
            };

            let result =
                poll_loop_swarm(&container, poll, agent_id, &task_id, &tracker, &broadcaster).await;
            if let Err(e) = container.cleanup().await {
                warn!(agent = %agent_id, "Container cleanup failed: {e}");
            }
            result
        };

        tracker.lock().await.remove(agent_id);

        // Check for conflicts with other active agents
        {
            let t = tracker.lock().await;
            for (a, b, files) in t.conflicts() {
                warn!("File conflict between {a} and {b}: {}", files.join(", "));
            }
        }

        match poll_result {
            Ok(()) => {
                info!(agent = %agent_id, task = %task_id, "Task completed successfully");

                // Store success event so clicking the task in the UI shows completion
                let _ = store
                    .store_event(&crate::events::PipelineEvent {
                        agent_id: agent_id.to_string(),
                        task_id: task_id.clone(),
                        stage: format!("attempt-{}", task.attempts),
                        status: crate::events::EventStatus::Success,
                        error: None,
                        timestamp: chrono::Utc::now(),
                    })
                    .await;

                // Attempt PR creation if base_branch is set
                let pr_url: Option<String> = if !base_branch.is_empty() {
                    info!(
                        agent = %agent_id,
                        branch = %branch,
                        base = %base_branch,
                        "PR creation requested (requires gh auth in container)"
                    );
                    None
                } else {
                    None
                };

                let _ = store
                    .complete_task(
                        &task_id,
                        Some("Pipeline completed successfully"),
                        Some(&branch),
                        pr_url.as_deref(),
                    )
                    .await;

                let _ = broadcaster.send(crate::broadcast::WsEvent::TaskUpdate {
                    task_id: task_id.clone(),
                    status: "done".to_string(),
                    pr_url: pr_url.clone(),
                    branch_name: Some(branch.clone()),
                });

                let _ = broadcaster.send(crate::broadcast::WsEvent::AgentStatus {
                    agent_id: agent_id.to_string(),
                    status: "idle".to_string(),
                    iteration: 0,
                    current_step: None,
                });

                // Store outcome in knowledge layer
                let knowledge_content = format!(
                    "Task '{}' completed successfully by {}. Branch: {}",
                    task.description, agent_id, branch
                );
                let _ = store
                    .store_knowledge(
                        &knowledge_content,
                        &task_id,
                        &["task", "success"],
                        Some(agent_id),
                        Some("system"),
                        task.project_id.as_deref(),
                        Some(&task_id),
                    )
                    .await;
            }
            Err(e) => {
                error!(agent = %agent_id, task = %task_id, "Task failed: {e}");

                // Store each attempt as a pipeline event so the UI shows retry history
                let error_summary: String = e.to_string().chars().take(500).collect();
                let _ = store
                    .store_event(&crate::events::PipelineEvent {
                        agent_id: agent_id.to_string(),
                        task_id: task_id.clone(),
                        stage: format!("attempt-{}", task.attempts),
                        status: crate::events::EventStatus::Failed,
                        error: Some(error_summary.clone()),
                        timestamp: chrono::Utc::now(),
                    })
                    .await;

                // Auto-retry: if we haven't exhausted max_attempts, requeue
                let can_retry = task.attempts < task.max_attempts;
                if can_retry {
                    warn!(
                        agent = %agent_id, task = %task_id,
                        attempt = task.attempts, max = task.max_attempts,
                        "Requeuing task for retry"
                    );
                    let _ = store.requeue_task(&task_id).await;
                    let _ = broadcaster.send(crate::broadcast::WsEvent::TaskUpdate {
                        task_id: task_id.clone(),
                        status: "open".to_string(),
                        pr_url: None,
                        branch_name: Some(branch.clone()),
                    });
                } else {
                    let _ = store.fail_task(&task_id, &e.to_string()).await;
                    let _ = broadcaster.send(crate::broadcast::WsEvent::TaskUpdate {
                        task_id: task_id.clone(),
                        status: "failed".to_string(),
                        pr_url: None,
                        branch_name: Some(branch.clone()),
                    });
                }

                let _ = broadcaster.send(crate::broadcast::WsEvent::AgentStatus {
                    agent_id: agent_id.to_string(),
                    status: "idle".to_string(),
                    iteration: 0,
                    current_step: None,
                });

                // Store failure in knowledge layer so other agents can learn
                let knowledge_content = format!(
                    "Task '{}' FAILED on agent {} (attempt {}/{}). Error: {}",
                    task.description, agent_id, task.attempts, task.max_attempts, e
                );
                let _ = store
                    .store_knowledge(
                        &knowledge_content,
                        &task_id,
                        &["task", "failure"],
                        Some(agent_id),
                        Some("system"),
                        task.project_id.as_deref(),
                        Some(&task_id),
                    )
                    .await;
            }
        }
    }
}

/// Event-driven swarm worker loop.
///
/// Instead of sleeping and re-polling, we:
/// 1. Spawn a background task that calls `container.wait_for_exit()` — this
///    blocks in Docker's event API (no CPU spin) until the container stops.
/// 2. In the foreground, tick every `interval` to stream new log lines and
///    step updates to WebSocket clients.
/// 3. The moment the wait task fires we do one final state read and return.
///
/// Clean up orphaned Docker containers from a previous run of this instance.
async fn cleanup_orphaned_containers(instance_id: &str) {
    let prefix = format!("clutter-{instance_id}-");
    info!(prefix = %prefix, "Cleaning up orphaned containers");

    if let Ok(docker) = bollard::Docker::connect_with_local_defaults() {
        use bollard::container::ListContainersOptions;
        use std::collections::HashMap;

        let opts = ListContainersOptions::<String> {
            all: true,
            filters: HashMap::from([("name".into(), vec![prefix.clone()])]),
            ..Default::default()
        };

        if let Ok(containers) = docker.list_containers(Some(opts)).await {
            for c in containers {
                if let Some(id) = c.id {
                    let name = c
                        .names
                        .as_ref()
                        .and_then(|n| n.first())
                        .map(|n| n.trim_start_matches('/'))
                        .unwrap_or("unknown");
                    info!(name = %name, "Removing orphaned container");
                    let _ = docker
                        .remove_container(
                            &id,
                            Some(bollard::container::RemoveContainerOptions {
                                force: true,
                                ..Default::default()
                            }),
                        )
                        .await;
                }
            }
        }
    }
}

/// Net result: no `sleep` busy-poll — the loop only wakes when there's
/// something to do.
pub(crate) async fn poll_loop_swarm(
    container: &AgentContainer,
    interval: Duration,
    agent_id: &str,
    task_id: &str,
    tracker: &Arc<Mutex<ConflictTracker>>,
    broadcaster: &Broadcaster,
) -> Result<()> {
    let mut last_step_count = 0;
    let mut last_log_count = 0;

    // Kick off the exit-wait in a background task so we can select! on it.
    let container_id = container.id().to_string();
    let docker_wait = {
        let cid = container_id.clone();
        // We need a fresh Docker handle — AgentContainer doesn't expose it,
        // so we connect a second one (cheap: just a local Unix socket handle).
        async move {
            let docker = bollard::Docker::connect_with_local_defaults()?;
            let mut stream = docker.wait_container(
                &cid,
                Some(WaitContainerOptions {
                    condition: "not-running",
                }),
            );
            let code = match stream.next().await {
                Some(Ok(body)) => body.status_code,
                _ => 0,
            };
            anyhow::Ok(code)
        }
    };
    tokio::pin!(docker_wait);

    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            // Container exited — do a final state read then return.
            exit_result = &mut docker_wait => {
                let exit_code = exit_result.unwrap_or(1);

                // Final state read
                match container.read_state().await {
                    Ok(Some(state)) => {
                        flush_steps(&state, &mut last_step_count, agent_id);
                        flush_logs(&state, &mut last_log_count, agent_id, task_id, broadcaster);
                        let touched: Vec<String> =
                            state.steps.iter().map(|s| s.name.clone()).collect();
                        tracker.lock().await.update(agent_id, touched);

                        match state.status {
                            AgentStatus::Done => return Ok(()),
                            AgentStatus::Failed => {
                                let err_msg = state
                                    .steps.iter().rev()
                                    .find(|s| s.status == StepStatus::Failed)
                                    .and_then(|s| s.error.as_deref())
                                    .unwrap_or("unknown error");
                                anyhow::bail!("Agent failed: {err_msg}");
                            }
                            _ => {}
                        }
                    }
                    Ok(None) => {
                        // No state.json means the agent didn't complete its pipeline.
                        // Even with exit code 0, this is a failure (e.g. entrypoint crash).
                        anyhow::bail!(
                            "Container exited (code {exit_code}) without writing state.json — \
                             agent likely crashed before starting the pipeline"
                        );
                    }
                    Err(e) => warn!(agent = %agent_id, "Final state read error: {e}"),
                }

                if exit_code != 0 {
                    anyhow::bail!("Container exited with code {exit_code}");
                }
                return Ok(());
            }

            // Periodic tick — stream new logs/steps while container is alive.
            _ = ticker.tick() => {
                match container.read_state().await {
                    Ok(Some(state)) => {
                        flush_steps(&state, &mut last_step_count, agent_id);
                        flush_logs(&state, &mut last_log_count, agent_id, task_id, broadcaster);

                        let touched: Vec<String> =
                            state.steps.iter().map(|s| s.name.clone()).collect();
                        tracker.lock().await.update(agent_id, touched);

                        match state.status {
                            AgentStatus::Done => return Ok(()),
                            AgentStatus::Failed => {
                                let err_msg = state
                                    .steps.iter().rev()
                                    .find(|s| s.status == StepStatus::Failed)
                                    .and_then(|s| s.error.as_deref())
                                    .unwrap_or("unknown error");
                                anyhow::bail!("Agent failed: {err_msg}");
                            }
                            AgentStatus::WaitingForInput => {
                                info!(
                                    agent = %agent_id,
                                    waiting_for = ?state.waiting_for,
                                    "Agent waiting for input"
                                );
                            }
                            _ => {}
                        }
                    }
                    Ok(None) => {} // state.json not written yet — keep waiting
                    Err(e) => warn!(agent = %agent_id, "State read error: {e}"),
                }
            }
        }
    }
}

fn flush_steps(state: &crate::state::AgentState, last: &mut usize, agent_id: &str) {
    for step in state.steps.iter().skip(*last) {
        let icon = match step.status {
            StepStatus::Success => "+",
            StepStatus::Failed => "!",
            StepStatus::Running => ">",
            StepStatus::Skipped => "-",
            StepStatus::Pending => ".",
        };
        info!(
            "[{agent_id}][{icon}] {} {} {}",
            step.name,
            step.status,
            step.error.as_deref().unwrap_or(""),
        );
    }
    *last = state.steps.len();
}

fn flush_logs(
    state: &crate::state::AgentState,
    last: &mut usize,
    agent_id: &str,
    task_id: &str,
    broadcaster: &Broadcaster,
) {
    if state.logs.len() > *last {
        let new_lines = state.logs[*last..].to_vec();
        *last = state.logs.len();
        let _ = broadcaster.send(crate::broadcast::WsEvent::SystemLog {
            agent_id: agent_id.to_string(),
            task_id: task_id.to_string(),
            lines: new_lines,
        });
    }
}

// system_cpu_usage() removed — replaced by ResourceMonitor in resources.rs
