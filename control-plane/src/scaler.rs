//! Auto-scaling agent pool.
//!
//! Watches the task queue and resource headroom, dynamically spawning or
//! draining agent workers to match demand.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, watch};
use tokio::task::JoinHandle;
use tracing::{info, warn};

use crate::broadcast::Broadcaster;
use crate::conflicts::ConflictTracker;
use crate::resources::ResourceMonitor;
use crate::store::EventStore;

/// Configuration for the auto-scaler.
#[derive(Clone)]
pub struct ScalerConfig {
    pub min_agents: usize,
    pub max_agents: usize,
    pub image: String,
    pub backend: String,
    pub default_repo: String,
    pub volumes: Vec<String>,
    pub nats_url: String,
    pub control_plane_url: String,
    pub max_cpu_pct: u64,
    pub poll_interval: Duration,
    pub instance_id: String,
}

/// Tracks a running agent worker.
struct AgentSlot {
    shutdown_tx: watch::Sender<bool>,
    handle: JoinHandle<()>,
}

/// Dynamic agent pool with auto-scaling.
pub struct AgentPool {
    agents: Mutex<HashMap<String, AgentSlot>>,
    next_id: Mutex<usize>,
    config: ScalerConfig,
    store: Arc<EventStore>,
    conflict_tracker: Arc<Mutex<ConflictTracker>>,
    broadcaster: Broadcaster,
    resource_monitor: ResourceMonitor,
}

impl AgentPool {
    pub fn new(
        config: ScalerConfig,
        store: Arc<EventStore>,
        broadcaster: Broadcaster,
        resource_monitor: ResourceMonitor,
    ) -> Arc<Self> {
        Arc::new(Self {
            agents: Mutex::new(HashMap::new()),
            next_id: Mutex::new(1),
            config,
            store,
            conflict_tracker: Arc::new(Mutex::new(ConflictTracker::new())),
            broadcaster,
            resource_monitor,
        })
    }

    /// Current number of active agents.
    pub async fn active_count(&self) -> usize {
        let agents = self.agents.lock().await;
        // Clean up finished agents
        agents.values().filter(|s| !s.handle.is_finished()).count()
    }

    /// Spawn a new agent worker. Returns the agent ID.
    pub async fn spawn_agent(self: &Arc<Self>) -> String {
        let mut next = self.next_id.lock().await;
        let agent_id = format!("{}-agent-{}", self.config.instance_id, *next);
        *next += 1;
        drop(next);

        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let pool = Arc::clone(self);
        let aid = agent_id.clone();

        let handle = tokio::spawn(async move {
            scalable_agent_worker(
                &aid,
                shutdown_rx,
                &pool.config,
                Arc::clone(&pool.store),
                Arc::clone(&pool.conflict_tracker),
                pool.broadcaster.clone(),
                pool.resource_monitor.clone(),
            )
            .await;
        });

        let mut agents = self.agents.lock().await;
        agents.insert(
            agent_id.clone(),
            AgentSlot {
                shutdown_tx,
                handle,
            },
        );

        info!(agent = %agent_id, "Agent spawned by auto-scaler");
        agent_id
    }

    /// Signal an idle agent to drain (finish current task then exit).
    pub async fn drain_one(&self) -> Option<String> {
        let mut agents = self.agents.lock().await;

        // Find a finished or idle agent to remove
        let to_remove: Option<String> = agents
            .iter()
            .find(|(_, slot)| slot.handle.is_finished())
            .map(|(id, _)| id.clone());

        if let Some(id) = to_remove {
            agents.remove(&id);
            info!(agent = %id, "Removed finished agent");
            return Some(id);
        }

        // Otherwise signal the highest-numbered agent to shut down
        if let Some((id, slot)) = agents.iter().max_by_key(|(id, _)| (*id).clone()) {
            let id = id.clone();
            let _ = slot.shutdown_tx.send(true);
            info!(agent = %id, "Signaled agent to drain");
            Some(id)
        } else {
            None
        }
    }

    /// Clean up agents that have finished.
    pub async fn cleanup_finished(&self) {
        let mut agents = self.agents.lock().await;
        let finished: Vec<String> = agents
            .iter()
            .filter(|(_, slot)| slot.handle.is_finished())
            .map(|(id, _)| id.clone())
            .collect();
        for id in finished {
            agents.remove(&id);
        }
    }

    /// Run the auto-scaler loop. Call this in a tokio::spawn.
    pub async fn run_scaler(self: Arc<Self>) {
        let interval = self.config.poll_interval;
        let min = self.config.min_agents;
        let max = self.config.max_agents;

        info!(
            min,
            max,
            interval_secs = interval.as_secs(),
            "Auto-scaler started"
        );

        // Spawn minimum agents at startup
        for _ in 0..min {
            self.spawn_agent().await;
        }

        let mut tick = tokio::time::interval(interval);
        loop {
            tick.tick().await;
            self.cleanup_finished().await;

            let active = self.active_count().await;
            let open_tasks = self.store.count_open_tasks().await.unwrap_or(0);

            // Check resource pressure
            let under_pressure = self
                .resource_monitor
                .check_pressure(self.config.max_cpu_pct, 90)
                .await
                .is_some();

            // ── Scale up ─────────────────────────────────────────────────
            if open_tasks > active && active < max && !under_pressure {
                let to_spawn = (open_tasks - active).min(max - active).min(2); // max 2 at a time
                for _ in 0..to_spawn {
                    self.spawn_agent().await;
                }
                info!(open_tasks, active, spawned = to_spawn, "Scaled up");
            }

            // ── Scale down ───────────────────────────────────────────────
            if open_tasks == 0 && active > min {
                self.drain_one().await;
                info!(active, min, "Scaled down (queue empty)");
            }

            // ── Enforce minimum ──────────────────────────────────────────
            if active < min {
                let to_spawn = min - active;
                for _ in 0..to_spawn {
                    self.spawn_agent().await;
                }
                info!(active, min, spawned = to_spawn, "Enforcing minimum agents");
            }
        }
    }
}

/// Agent worker that respects a shutdown signal.
/// Same logic as the existing `agent_worker` in main.rs but with a
/// shutdown channel — when signaled, finishes the current task then exits.
async fn scalable_agent_worker(
    agent_id: &str,
    mut shutdown_rx: watch::Receiver<bool>,
    config: &ScalerConfig,
    store: Arc<EventStore>,
    tracker: Arc<Mutex<ConflictTracker>>,
    broadcaster: Broadcaster,
    resource_monitor: ResourceMonitor,
) {
    loop {
        // Check shutdown signal
        if *shutdown_rx.borrow() {
            info!(agent = %agent_id, "Agent received shutdown signal, exiting");
            break;
        }

        // Resource pressure check
        if let Some(backoff) = resource_monitor
            .check_pressure(config.max_cpu_pct, 90)
            .await
        {
            tokio::time::sleep(backoff).await;
            continue;
        }

        // Try to claim a task
        let task = match store.claim_task(agent_id).await {
            Ok(Some(t)) => t,
            Ok(None) => {
                // No tasks — wait for NATS notification or timeout
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(30)) => {}
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            info!(agent = %agent_id, "Agent shutting down (idle)");
                            break;
                        }
                    }
                }
                continue;
            }
            Err(e) => {
                warn!(agent = %agent_id, "Claim error: {e}");
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };

        // Delegate task execution to shared worker logic
        let worker_config = crate::worker::AgentWorkerConfig {
            image: config.image.clone(),
            default_repo: config.default_repo.clone(),
            volumes: config.volumes.clone(),
            nats_url: config.nats_url.clone(),
            backend: config.backend.clone(),
            control_plane_url: config.control_plane_url.clone(),
        };

        let _ = crate::worker::run_task(
            agent_id,
            &task,
            &worker_config,
            &store,
            &tracker,
            &broadcaster,
        )
        .await;
    }
}
