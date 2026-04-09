use clutter_control_plane::{
    alerting::AlertEngine, broadcast::new_broadcaster, conflicts::ConflictTracker, dashboard,
    scaler, store::EventStore, worker,
};

use anyhow::Result;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tracing::{error, info, warn};

use super::worker::{agent_worker, build_metrics_backend};

#[allow(clippy::too_many_arguments)]
pub async fn execute(
    port: u16,
    surreal_url: String,
    surreal_user: String,
    surreal_pass: String,
    nats_url: Option<String>,
    agent_count: usize,
    min_agents: usize,
    max_agents: usize,
    image: String,
    volume: Vec<String>,
    default_repo: String,
    max_cpu_pct: u64,
    backend: String,
    task_timeout_mins: u64,
    instance_id: Option<String>,
) -> Result<()> {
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
    #[cfg(feature = "docker")]
    if backend == "docker" {
        cleanup_orphaned_containers(&instance_id).await;
    }

    let store = Arc::new(EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await?);
    let broadcaster = new_broadcaster();

    // NATS subscriber — fan events out over WebSocket
    if let Some(ref nurl) = nats_url {
        let nurl = nurl.clone();
        let su = surreal_url.clone();
        let suser = surreal_user.clone();
        let spass = surreal_pass.clone();
        let bc = broadcaster.clone();
        tokio::spawn(async move {
            if let Ok(sub_store) = EventStore::connect(&su, &suser, &spass).await
                && let Err(e) =
                    clutter_control_plane::nats::subscribe_store_and_broadcast(&nurl, sub_store, bc)
                        .await
            {
                error!("NATS subscriber error: {e}");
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
    let resource_monitor = clutter_control_plane::resources::ResourceMonitor::new();
    let metrics_backend = build_metrics_backend(&backend).await;
    resource_monitor.spawn_collector(Duration::from_secs(5), broadcaster.clone(), metrics_backend);

    // Save backend string for the serve call (before it moves into Arc)
    let backend_for_serve = backend.clone();

    // Clone values for auto-scaler before they move into Arc for fixed pool
    let image_for_scaler = image.clone();
    let default_repo_for_scaler = default_repo.clone();
    let volumes_for_scaler = volume.clone();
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
        let default_repo = Arc::new(default_repo);
        let backend = Arc::new(backend);

        for idx in 0..agent_count {
            let store = Arc::clone(&store);
            let tracker = Arc::clone(&conflict_tracker);
            let volumes = Arc::clone(&volumes);
            let image = Arc::clone(&image);
            let nats_url_pool = Arc::clone(&nats_url_pool);
            let default_repo = Arc::clone(&default_repo);
            let backend = Arc::clone(&backend);
            let self_url = Arc::clone(&self_url);
            let broadcaster = broadcaster.clone();
            let monitor = resource_monitor.clone();

            tokio::spawn(async move {
                let agent_id = format!("agent-{}", idx + 1);
                let wc = worker::AgentWorkerConfig {
                    image: image.to_string(),
                    default_repo: default_repo.to_string(),
                    volumes: volumes.to_vec(),
                    nats_url: nats_url_pool.to_string(),
                    backend: backend.to_string(),
                    control_plane_url: self_url.to_string(),
                };
                agent_worker(
                    &agent_id,
                    wc,
                    store,
                    tracker,
                    broadcaster,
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
            control_plane_url: format!("http://127.0.0.1:{port}"),
            max_cpu_pct,
            poll_interval: Duration::from_secs(10),
            instance_id: instance_id.clone(),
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

    // Alert engine — reads webhook URL from CLUTTER_ALERT_WEBHOOK env var
    let webhook_url = std::env::var("CLUTTER_ALERT_WEBHOOK").ok();
    let alert_engine = AlertEngine::new(Arc::clone(&store), resource_monitor.clone(), webhook_url);
    let alert_engine_bg = alert_engine.clone();
    tokio::spawn(async move { alert_engine_bg.run().await });
    info!("Alert engine started");

    dashboard::serve_with_backend(
        store,
        broadcaster,
        port,
        nats_url,
        Some(resource_monitor),
        backend_for_serve,
        Some(alert_engine),
    )
    .await
}

/// Clean up orphaned Docker containers from a previous run of this instance.
#[cfg(feature = "docker")]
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
