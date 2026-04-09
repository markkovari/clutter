use clutter_control_plane::{
    broadcast::Broadcaster, conflicts::ConflictTracker, store::EventStore, worker,
};

use futures_util::StreamExt as _;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tracing::{error, warn};

/// Shared agent worker loop used by both `swarm` and `serve` commands.
///
/// Each worker continuously claims tasks, runs them, and waits for more work.
/// Back-pressure is applied when system resources exceed the given thresholds.
pub async fn agent_worker(
    agent_id: &str,
    config: worker::AgentWorkerConfig,
    store: Arc<EventStore>,
    tracker: Arc<Mutex<ConflictTracker>>,
    broadcaster: Broadcaster,
    max_cpu_pct: u64,
    resource_monitor: clutter_control_plane::resources::ResourceMonitor,
) {
    // Connect to NATS for event-driven task dispatch (best-effort; falls back to polling)
    let nats_client = clutter_control_plane::nats::connect(&config.nats_url)
        .await
        .ok();
    let nats_sub: Option<async_nats::Subscriber> = match &nats_client {
        Some(c) => c.subscribe("tasks.available").await.ok(),
        None => {
            warn!(agent = %agent_id, "Could not connect to NATS — falling back to 3s poll");
            None
        }
    };
    let nats_sub = nats_sub.map(|s| tokio::sync::Mutex::new(s));

    loop {
        if let Some(backoff) = resource_monitor.check_pressure(max_cpu_pct, 90).await {
            warn!(
                agent = %agent_id,
                backoff_ms = backoff.as_millis() as u64,
                "Resource pressure — backing off before claiming next task"
            );
            tokio::time::sleep(backoff).await;
            continue;
        }

        let task = match store.claim_task(agent_id).await {
            Ok(Some(t)) => t,
            Ok(None) => {
                if let Some(ref sub_mutex) = nats_sub {
                    let mut sub = sub_mutex.lock().await;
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

        let _ = worker::run_task(agent_id, &task, &config, &store, &tracker, &broadcaster).await;
    }
}

/// Build the appropriate metrics backend based on the configured backend string
/// and available compiled features.
pub async fn build_metrics_backend(
    backend: &str,
) -> clutter_control_plane::resources::MetricsBackend {
    #[cfg(feature = "k8s")]
    if backend == "k8s"
        && let Ok(client) = kube::Client::try_default().await
    {
        return clutter_control_plane::resources::MetricsBackend::Kubernetes(client);
    }

    #[cfg(feature = "docker")]
    {
        if let Ok(d) = bollard::Docker::connect_with_local_defaults() {
            return clutter_control_plane::resources::MetricsBackend::Docker(d);
        }
    }

    let _ = backend; // suppress unused warning when both features disabled
    clutter_control_plane::resources::MetricsBackend::None
}
