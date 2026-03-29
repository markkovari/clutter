use clutter_control_plane::{
    broadcast::new_broadcaster, conflicts::ConflictTracker, store::EventStore, worker,
};

use anyhow::Result;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tracing::{error, info, warn};

use super::worker::{agent_worker, build_metrics_backend};

#[allow(clippy::too_many_arguments)]
pub async fn execute(
    image: String,
    repo: String,
    agent_count: usize,
    volume: Vec<String>,
    nats_url: String,
    surreal_url: String,
    surreal_user: String,
    surreal_pass: String,
    max_cpu_pct: u64,
    backend: String,
    task_timeout_mins: u64,
) -> Result<()> {
    let store = Arc::new(EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await?);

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
                    clutter_control_plane::nats::subscribe_and_store(&nats_url_clone, sub_store)
                        .await
                {
                    error!("NATS subscriber error: {e}");
                }
            }
        });
    }

    let broadcaster = new_broadcaster();
    let conflict_tracker = Arc::new(Mutex::new(ConflictTracker::new()));
    let volumes = Arc::new(volume);
    let image = Arc::new(image);
    let repo = Arc::new(repo);
    let nats_url = Arc::new(nats_url);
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
    let resource_monitor = clutter_control_plane::resources::ResourceMonitor::new();
    let metrics_backend = build_metrics_backend(&backend).await;
    resource_monitor.spawn_collector(Duration::from_secs(5), broadcaster.clone(), metrics_backend);

    // Spawn up to `agent_count` workers; each worker loops claiming tasks
    let mut handles = Vec::new();
    for idx in 0..agent_count {
        let store = Arc::clone(&store);
        let tracker = Arc::clone(&conflict_tracker);
        let volumes = Arc::clone(&volumes);
        let image = Arc::clone(&image);
        let repo = Arc::clone(&repo);
        let nats_url = Arc::clone(&nats_url);
        let backend = Arc::clone(&backend);
        let control_plane_url = Arc::clone(&control_plane_url);
        let broadcaster = broadcaster.clone();
        let monitor = resource_monitor.clone();

        let handle = tokio::spawn(async move {
            let agent_id = format!("agent-{}", idx + 1);
            let wc = worker::AgentWorkerConfig {
                image: image.to_string(),
                default_repo: repo.to_string(),
                volumes: volumes.to_vec(),
                nats_url: nats_url.to_string(),
                backend: backend.to_string(),
                control_plane_url: control_plane_url.to_string(),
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
        handles.push(handle);
    }

    for h in handles {
        let _ = h.await;
    }

    info!("Swarm completed — all agents finished");
    Ok(())
}
