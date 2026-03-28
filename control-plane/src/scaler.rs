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
#[allow(dead_code)]
pub struct ScalerConfig {
    pub min_agents: usize,
    pub max_agents: usize,
    pub image: String,
    pub backend: String,
    pub default_repo: String,
    pub volumes: Vec<String>,
    pub nats_url: String,
    pub base_branch: String,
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

            let actions =
                compute_scaling_actions(active, open_tasks, min, max, under_pressure);

            // ── Scale up ─────────────────────────────────────────────────
            if actions.spawn_up > 0 {
                for _ in 0..actions.spawn_up {
                    self.spawn_agent().await;
                }
                info!(open_tasks, active, spawned = actions.spawn_up, "Scaled up");
            }

            // ── Scale down ───────────────────────────────────────────────
            if actions.drain {
                self.drain_one().await;
                info!(active, min, "Scaled down (queue empty)");
            }

            // ── Enforce minimum ──────────────────────────────────────────
            if actions.spawn_min > 0 {
                for _ in 0..actions.spawn_min {
                    self.spawn_agent().await;
                }
                info!(active, min, spawned = actions.spawn_min, "Enforcing minimum agents");
            }
        }
    }
}

/// Result of the auto-scaler's per-tick decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScalingActions {
    /// Number of agents to spawn for demand (scale-up).
    pub spawn_up: usize,
    /// Whether to drain one idle agent (scale-down).
    pub drain: bool,
    /// Number of agents to spawn to enforce the minimum.
    pub spawn_min: usize,
}

/// Pure function that computes scaling actions for one tick.
///
/// Mirrors the three independent checks in `run_scaler`:
///   1. Scale up when demand exceeds capacity (capped at 2 per tick).
///   2. Scale down when queue is empty and above minimum.
///   3. Enforce minimum when agents have dropped below `min`.
///
/// Because these are independent `if` blocks (not `if-else`), multiple
/// actions can fire in the same tick (e.g. scale-up + enforce-minimum
/// are not mutually exclusive when `active` is stale).
pub(crate) fn compute_scaling_actions(
    active: usize,
    open_tasks: usize,
    min: usize,
    max: usize,
    under_pressure: bool,
) -> ScalingActions {
    let spawn_up = if open_tasks > active && active < max && !under_pressure {
        (open_tasks - active).min(max - active).min(2)
    } else {
        0
    };

    let drain = open_tasks == 0 && active > min;

    let spawn_min = if active < min { min - active } else { 0 };

    ScalingActions {
        spawn_up,
        drain,
        spawn_min,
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
    use crate::docker::AgentContainer;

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

        let task_id = task.id.clone().unwrap_or_default();
        let effective_repo = task
            .repo_url
            .as_deref()
            .filter(|u| !u.is_empty())
            .unwrap_or(&config.default_repo);

        if effective_repo.is_empty() {
            warn!(agent = %agent_id, task = %task_id, "No repo URL — skipping");
            let _ = store.fail_task(&task_id, "No repo URL configured").await;
            continue;
        }

        let branch = format!(
            "{}/{}",
            agent_id,
            task.description
                .to_lowercase()
                .chars()
                .map(|c| if c.is_alphanumeric() { c } else { '-' })
                .take(40)
                .collect::<String>()
                .trim_matches('-')
        );

        let container_name = format!(
            "clutter-{}-{}",
            agent_id,
            task_id.chars().take(8).collect::<String>()
        );

        info!(agent = %agent_id, task = %task_id, desc = %task.description, "Claimed task");

        // Broadcast agent status so the dashboard shows it
        let _ = broadcaster.send(crate::broadcast::WsEvent::AgentStatus {
            agent_id: agent_id.to_string(),
            status: "running".to_string(),
            iteration: 0,
            current_step: Some(task.description.chars().take(60).collect()),
        });

        // Build environment
        let docker_nats = config
            .nats_url
            .replace("localhost", "host.docker.internal")
            .replace("127.0.0.1", "host.docker.internal");
        let docker_cp_url = config
            .control_plane_url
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
        if !config.control_plane_url.is_empty() {
            env_extra.push(format!("CONTROL_PLANE_URL={docker_cp_url}"));
        }
        // Pass per-task max_turns (0 = agent-runner uses its default of 30)
        if task.max_turns > 0 {
            env_extra.push(format!("MAX_TURNS={}", task.max_turns));
        }
        if let Ok(key) = std::env::var("ANTHROPIC_API_KEY") {
            if !key.is_empty() {
                env_extra.push(format!("ANTHROPIC_API_KEY={key}"));
            }
        }
        if let Ok(output) = std::process::Command::new("gh")
            .args(["auth", "token"])
            .output()
        {
            let token = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !token.is_empty() && output.status.success() {
                env_extra.push(format!("GH_TOKEN={token}"));
            }
        }

        // Register agent as active
        tracker.lock().await.update(agent_id, vec![]);

        // Run the container
        let poll_result = if config.backend == "k8s" {
            use crate::k8s::AgentJob;
            let job_name = container_name.replace('_', "-").to_lowercase();
            let job_name = if job_name.len() > 63 {
                job_name[..63].to_string()
            } else {
                job_name
            };
            match AgentJob::start(&config.image, effective_repo, &job_name, &env_extra).await {
                Ok(job) => {
                    let result = match job.wait_for_exit().await {
                        Ok(0) => Ok(()),
                        Ok(code) => Err(anyhow::anyhow!("K8s Job exited with code {code}")),
                        Err(e) => Err(e),
                    };
                    let _ = job.cleanup().await;
                    result
                }
                Err(e) => {
                    let _ = store.fail_task(&task_id, &e.to_string()).await;
                    tracker.lock().await.remove(agent_id);
                    continue;
                }
            }
        } else {
            // Docker backend
            match AgentContainer::start(
                &config.image,
                effective_repo,
                &container_name,
                &config.volumes,
                &env_extra,
            )
            .await
            {
                Ok(container) => {
                    // Turns are the fuel — enforced by agent-runner's --max-turns
                    let code = container.wait_for_exit().await.unwrap_or(1);
                    let result = if code == 0 {
                        Ok(())
                    } else {
                        Err(anyhow::anyhow!("Container exited with code {code}"))
                    };
                    let _ = container.cleanup().await;
                    result
                }
                Err(e) => {
                    let _ = store.fail_task(&task_id, &e.to_string()).await;
                    tracker.lock().await.remove(agent_id);
                    continue;
                }
            }
        };

        tracker.lock().await.remove(agent_id);

        // Broadcast idle status
        let _ = broadcaster.send(crate::broadcast::WsEvent::AgentStatus {
            agent_id: agent_id.to_string(),
            status: "idle".to_string(),
            iteration: 0,
            current_step: None,
        });

        match poll_result {
            Ok(()) => {
                info!(agent = %agent_id, task = %task_id, "Task completed");
                let knowledge_content = format!(
                    "Task '{}' completed by {}. Branch: {}",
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
                let _ = store
                    .complete_task(&task_id, Some("Pipeline completed"), Some(&branch), None)
                    .await;
                let _ = broadcaster.send(crate::broadcast::WsEvent::TaskUpdate {
                    task_id: task_id.clone(),
                    status: "done".to_string(),
                    pr_url: None,
                    branch_name: Some(branch),
                });
            }
            Err(e) => {
                warn!(agent = %agent_id, task = %task_id, "Task failed: {e}");
                let knowledge_content =
                    format!("Task '{}' FAILED on {}: {e}", task.description, agent_id);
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

                if task.attempts < task.max_attempts {
                    let _ = store.requeue_task(&task_id).await;
                    let _ = broadcaster.send(crate::broadcast::WsEvent::TaskUpdate {
                        task_id: task_id.clone(),
                        status: "open".to_string(),
                        pr_url: None,
                        branch_name: Some(branch),
                    });
                } else {
                    let _ = store.fail_task(&task_id, &e.to_string()).await;
                    let _ = broadcaster.send(crate::broadcast::WsEvent::TaskUpdate {
                        task_id: task_id.clone(),
                        status: "failed".to_string(),
                        pr_url: None,
                        branch_name: Some(branch),
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broadcast;

    // ── Helper ──────────────────────────────────────────────────────────

    fn default_config() -> ScalerConfig {
        ScalerConfig {
            min_agents: 2,
            max_agents: 6,
            image: "test:latest".into(),
            backend: "docker".into(),
            default_repo: "https://github.com/test/repo".into(),
            volumes: vec![],
            nats_url: "nats://localhost:4222".into(),
            base_branch: "main".into(),
            control_plane_url: "http://localhost:4000".into(),
            max_cpu_pct: 80,
            poll_interval: Duration::from_secs(5),
            instance_id: "test".into(),
        }
    }

    async fn test_pool() -> (Arc<AgentPool>, tempfile::TempDir) {
        let (store, dir) = EventStore::connect_temp().await.unwrap();
        let broadcaster = broadcast::new_broadcaster();
        let monitor = ResourceMonitor::new();
        let pool = AgentPool::new(default_config(), Arc::new(store), broadcaster, monitor);
        (pool, dir)
    }

    // ════════════════════════════════════════════════════════════════════
    // compute_scaling_actions — pure decision logic
    // ════════════════════════════════════════════════════════════════════

    // ── Scale-up ────────────────────────────────────────────────────────

    #[test]
    fn scale_up_when_demand_exceeds_active() {
        let a = compute_scaling_actions(1, 3, 1, 6, false);
        assert_eq!(a.spawn_up, 2); // capped at 2 per tick
        assert!(!a.drain);
        assert_eq!(a.spawn_min, 0);
    }

    #[test]
    fn scale_up_capped_by_max() {
        // active=5, open=10, max=6 → only 1 slot left
        let a = compute_scaling_actions(5, 10, 1, 6, false);
        assert_eq!(a.spawn_up, 1);
    }

    #[test]
    fn scale_up_capped_at_two_per_tick() {
        // 10 open, 0 active, max=20 → still only 2
        let a = compute_scaling_actions(0, 10, 0, 20, false);
        assert_eq!(a.spawn_up, 2);
    }

    #[test]
    fn no_scale_up_at_max() {
        let a = compute_scaling_actions(6, 10, 1, 6, false);
        assert_eq!(a.spawn_up, 0);
    }

    #[test]
    fn no_scale_up_when_demand_met() {
        let a = compute_scaling_actions(3, 3, 1, 6, false);
        assert_eq!(a.spawn_up, 0);
    }

    #[test]
    fn no_scale_up_under_pressure() {
        let a = compute_scaling_actions(1, 5, 1, 6, true);
        assert_eq!(a.spawn_up, 0);
    }

    #[test]
    fn no_scale_up_when_no_tasks() {
        let a = compute_scaling_actions(2, 0, 1, 6, false);
        assert_eq!(a.spawn_up, 0);
    }

    // ── Scale-down ──────────────────────────────────────────────────────

    #[test]
    fn scale_down_when_queue_empty_above_min() {
        let a = compute_scaling_actions(3, 0, 2, 6, false);
        assert!(a.drain);
    }

    #[test]
    fn no_scale_down_at_minimum() {
        let a = compute_scaling_actions(2, 0, 2, 6, false);
        assert!(!a.drain);
    }

    #[test]
    fn no_scale_down_below_minimum() {
        let a = compute_scaling_actions(1, 0, 2, 6, false);
        assert!(!a.drain);
    }

    #[test]
    fn no_scale_down_with_open_tasks() {
        let a = compute_scaling_actions(3, 1, 2, 6, false);
        assert!(!a.drain);
    }

    // ── Enforce minimum ─────────────────────────────────────────────────

    #[test]
    fn enforce_min_when_below() {
        let a = compute_scaling_actions(0, 0, 3, 6, false);
        assert_eq!(a.spawn_min, 3);
    }

    #[test]
    fn enforce_min_partial() {
        let a = compute_scaling_actions(1, 0, 3, 6, false);
        assert_eq!(a.spawn_min, 2);
    }

    #[test]
    fn no_enforce_min_when_at_min() {
        let a = compute_scaling_actions(3, 0, 3, 6, false);
        assert_eq!(a.spawn_min, 0);
    }

    #[test]
    fn no_enforce_min_when_above() {
        let a = compute_scaling_actions(5, 0, 3, 6, false);
        assert_eq!(a.spawn_min, 0);
    }

    // ── Combined / edge cases ───────────────────────────────────────────

    #[test]
    fn scale_down_and_enforce_min_do_not_both_fire() {
        // active > min required for drain, active < min required for enforce
        // These are mutually exclusive by definition.
        for active in 0..10 {
            for min in 0..10 {
                let a = compute_scaling_actions(active, 0, min, 10, false);
                assert!(
                    !(a.drain && a.spawn_min > 0),
                    "drain and enforce_min should be mutually exclusive \
                     (active={active}, min={min})"
                );
            }
        }
    }

    #[test]
    fn scale_up_and_enforce_min_can_both_fire() {
        // active=0, open=5, min=3, max=6 → scale_up=2, enforce_min=3
        let a = compute_scaling_actions(0, 5, 3, 6, false);
        assert_eq!(a.spawn_up, 2);
        assert_eq!(a.spawn_min, 3);
    }

    #[test]
    fn zero_min_zero_max_does_nothing() {
        let a = compute_scaling_actions(0, 5, 0, 0, false);
        assert_eq!(a.spawn_up, 0);
        assert!(!a.drain);
        assert_eq!(a.spawn_min, 0);
    }

    #[test]
    fn pressure_blocks_scale_up_but_not_minimum() {
        let a = compute_scaling_actions(0, 5, 2, 6, true);
        assert_eq!(a.spawn_up, 0); // blocked by pressure
        assert_eq!(a.spawn_min, 2); // still enforced
    }

    // ════════════════════════════════════════════════════════════════════
    // AgentPool — integration-level unit tests
    // ════════════════════════════════════════════════════════════════════

    #[tokio::test]
    async fn pool_starts_empty() {
        let (pool, _dir) = test_pool().await;
        assert_eq!(pool.active_count().await, 0);
    }

    #[tokio::test]
    async fn spawn_increments_active_count() {
        let (pool, _dir) = test_pool().await;
        pool.spawn_agent().await;
        pool.spawn_agent().await;
        // Workers will fail fast (no Docker), but haven't been cleaned up yet
        // so they still count as active until finished.
        let count = pool.active_count().await;
        // Depending on timing, workers may finish instantly. Either way, the
        // agent slots exist in the map.
        let map_size = pool.agents.lock().await.len();
        assert_eq!(map_size, 2);
        assert!(count <= 2);
    }

    #[tokio::test]
    async fn agent_ids_are_sequential() {
        let (pool, _dir) = test_pool().await;
        let id1 = pool.spawn_agent().await;
        let id2 = pool.spawn_agent().await;
        assert_eq!(id1, "test-agent-1");
        assert_eq!(id2, "test-agent-2");
    }

    #[tokio::test]
    async fn drain_one_returns_none_when_empty() {
        let (pool, _dir) = test_pool().await;
        assert!(pool.drain_one().await.is_none());
    }

    #[tokio::test]
    async fn drain_one_removes_or_signals_agent() {
        let (pool, _dir) = test_pool().await;
        pool.spawn_agent().await;
        // Give the worker a moment to start and potentially finish
        tokio::time::sleep(Duration::from_millis(50)).await;
        let drained = pool.drain_one().await;
        assert!(drained.is_some());
    }

    #[tokio::test]
    async fn cleanup_finished_removes_done_agents() {
        let (pool, _dir) = test_pool().await;
        pool.spawn_agent().await;

        // Signal the agent to shut down, then wait for it to finish.
        {
            let agents = pool.agents.lock().await;
            for (_, slot) in agents.iter() {
                let _ = slot.shutdown_tx.send(true);
            }
        }
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let agents = pool.agents.lock().await;
            if agents.values().all(|s| s.handle.is_finished()) {
                break;
            }
        }

        pool.cleanup_finished().await;
        let map_size = pool.agents.lock().await.len();
        assert_eq!(map_size, 0);
    }
}
