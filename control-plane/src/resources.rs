use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sysinfo::System;
use tokio::sync::RwLock;
use tracing::{debug, warn};

use crate::broadcast::{Broadcaster, WsEvent};

/// Snapshot of system-wide resource usage.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SystemMetrics {
    pub cpu_usage_pct: f32,
    pub memory_used_mb: u64,
    pub memory_total_mb: u64,
    pub memory_usage_pct: f32,
    pub timestamp: String,
}

/// Per-agent resource snapshot (populated when running Docker containers).
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct AgentMetrics {
    pub agent_id: String,
    pub cpu_usage_pct: f32,
    pub memory_used_mb: u64,
    pub timestamp: String,
}

/// Combined metrics response for the API.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct MetricsSnapshot {
    pub system: SystemMetrics,
    pub agents: Vec<AgentMetrics>,
}

/// Which backend to collect per-agent metrics from.
pub enum MetricsBackend {
    /// Collect from Docker container stats.
    #[cfg(feature = "docker")]
    Docker(bollard::Docker),
    /// Collect from Kubernetes metrics API (node + pod metrics).
    #[cfg(feature = "k8s")]
    Kubernetes(kube::Client),
    /// No per-agent metrics — system metrics only.
    None,
}

/// Shared resource monitor that collects system + per-agent metrics.
#[derive(Clone)]
pub struct ResourceMonitor {
    inner: Arc<RwLock<MonitorState>>,
}

struct MonitorState {
    sys: System,
    latest_system: Option<SystemMetrics>,
    latest_agents: HashMap<String, AgentMetrics>,
    /// Consecutive samples above CPU threshold (for backoff calculation).
    consecutive_pressure: u32,
}

impl Default for ResourceMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl ResourceMonitor {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(RwLock::new(MonitorState {
                sys: System::new_all(),
                latest_system: None,
                latest_agents: HashMap::new(),
                consecutive_pressure: 0,
            })),
        }
    }

    /// Sample system CPU + memory. Call this periodically.
    pub async fn refresh_system(&self) {
        let mut state = self.inner.write().await;
        state.sys.refresh_cpu_usage();
        state.sys.refresh_memory();

        let cpu = state.sys.global_cpu_usage();
        let mem_used = state.sys.used_memory() / (1024 * 1024);
        let mem_total = state.sys.total_memory() / (1024 * 1024);
        let mem_pct = if mem_total > 0 {
            (mem_used as f32 / mem_total as f32) * 100.0
        } else {
            0.0
        };

        state.latest_system = Some(SystemMetrics {
            cpu_usage_pct: cpu,
            memory_used_mb: mem_used,
            memory_total_mb: mem_total,
            memory_usage_pct: mem_pct,
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
    }

    /// Replace system metrics with K8s node-level metrics.
    #[cfg(feature = "k8s")]
    async fn refresh_k8s_system(&self, client: &kube::Client) {
        let request = match http::Request::get("/apis/metrics.k8s.io/v1beta1/nodes").body(vec![]) {
            Ok(r) => r,
            Err(_) => {
                self.refresh_system().await;
                return;
            }
        };

        match client.request_text(request).await {
            Ok(text) => {
                if let Ok(parsed) = serde_json::from_str::<K8sNodeMetricsList>(&text) {
                    self.apply_k8s_node_metrics(&parsed).await;
                }
            }
            Err(e) => {
                debug!("Failed to fetch K8s node metrics: {e}");
                // Fall back to local sysinfo
                self.refresh_system().await;
            }
        }
    }

    #[cfg(feature = "k8s")]
    async fn apply_k8s_node_metrics(&self, metrics: &K8sNodeMetricsList) {
        let mut state = self.inner.write().await;

        // Aggregate across all nodes
        let mut total_cpu_nano: u64 = 0;
        let mut total_memory_bytes: u64 = 0;

        for node in &metrics.items {
            total_cpu_nano += parse_k8s_cpu(&node.usage.cpu);
            total_memory_bytes += parse_k8s_memory(&node.usage.memory);
        }

        // Get allocatable from node status for percentages (fall back to sysinfo)
        state.sys.refresh_memory();
        let mem_total = state.sys.total_memory() / (1024 * 1024);
        let mem_used = total_memory_bytes / (1024 * 1024);
        // CPU: nanocores → percentage (normalize per 1 core = 1_000_000_000 nanocores)
        // Use number of CPUs from sysinfo for percentage calculation
        state.sys.refresh_cpu_usage();
        let num_cpus = state.sys.cpus().len().max(1) as f32;
        let cpu_pct = (total_cpu_nano as f32 / (num_cpus * 1_000_000_000.0)) * 100.0;

        let mem_pct = if mem_total > 0 {
            (mem_used as f32 / mem_total as f32) * 100.0
        } else {
            0.0
        };

        state.latest_system = Some(SystemMetrics {
            cpu_usage_pct: cpu_pct.min(100.0),
            memory_used_mb: mem_used,
            memory_total_mb: mem_total,
            memory_usage_pct: mem_pct,
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
    }

    /// Collect per-agent metrics from K8s pod metrics.
    #[cfg(feature = "k8s")]
    async fn collect_k8s_agent_stats(&self, client: &kube::Client) {
        // Query pod metrics across all namespaces with agent label
        let url =
            "/apis/metrics.k8s.io/v1beta1/pods?labelSelector=app.kubernetes.io/part-of=clutter";
        let request = match http::Request::get(url).body(vec![]) {
            Ok(r) => r,
            Err(_) => return,
        };

        match client.request_text(request).await {
            Ok(text) => {
                if let Ok(parsed) = serde_json::from_str::<K8sPodMetricsList>(&text) {
                    let mut state = self.inner.write().await;
                    // Clear stale agents — rebuild from current pod list
                    let mut seen = std::collections::HashSet::new();

                    for pod in &parsed.items {
                        let pod_name = pod
                            .metadata
                            .as_ref()
                            .and_then(|m| m.name.as_deref())
                            .unwrap_or("unknown");

                        // Extract agent ID from pod name or labels
                        let agent_id = pod_name
                            .strip_prefix("clutter-agent-")
                            .or_else(|| pod_name.strip_prefix("clutter-"))
                            .unwrap_or(pod_name)
                            .to_string();

                        let mut cpu_nano: u64 = 0;
                        let mut mem_bytes: u64 = 0;

                        for container in &pod.containers {
                            cpu_nano += parse_k8s_cpu(&container.usage.cpu);
                            mem_bytes += parse_k8s_memory(&container.usage.memory);
                        }

                        let cpu_pct = (cpu_nano as f32 / 1_000_000_000.0) * 100.0;
                        let memory_mb = mem_bytes / (1024 * 1024);

                        seen.insert(agent_id.clone());
                        state.latest_agents.insert(
                            agent_id.clone(),
                            AgentMetrics {
                                agent_id,
                                cpu_usage_pct: cpu_pct,
                                memory_used_mb: memory_mb,
                                timestamp: chrono::Utc::now().to_rfc3339(),
                            },
                        );
                    }

                    // Remove agents that no longer have pods
                    state.latest_agents.retain(|k, _| seen.contains(k));
                }
            }
            Err(e) => {
                debug!("Failed to fetch K8s pod metrics: {e}");
            }
        }
    }

    /// Update per-agent metrics (called from Docker stats or similar).
    pub async fn update_agent(&self, agent_id: &str, cpu_pct: f32, memory_mb: u64) {
        let mut state = self.inner.write().await;
        state.latest_agents.insert(
            agent_id.to_string(),
            AgentMetrics {
                agent_id: agent_id.to_string(),
                cpu_usage_pct: cpu_pct,
                memory_used_mb: memory_mb,
                timestamp: chrono::Utc::now().to_rfc3339(),
            },
        );
    }

    /// Remove agent metrics when it's done.
    #[allow(dead_code)] // used via lib.rs in integration tests
    pub async fn remove_agent(&self, agent_id: &str) {
        let mut state = self.inner.write().await;
        state.latest_agents.remove(agent_id);
    }

    /// Get a full metrics snapshot for the API.
    pub async fn snapshot(&self) -> Option<MetricsSnapshot> {
        let state = self.inner.read().await;
        state.latest_system.as_ref().map(|sys| MetricsSnapshot {
            system: sys.clone(),
            agents: state.latest_agents.values().cloned().collect(),
        })
    }

    /// Check if system is under resource pressure (CPU or memory above threshold).
    /// Returns the backoff duration if pressure detected, None otherwise.
    pub async fn check_pressure(&self, max_cpu_pct: u64, max_memory_pct: u64) -> Option<Duration> {
        let mut state = self.inner.write().await;

        let cpu_over = state
            .latest_system
            .as_ref()
            .is_some_and(|m| m.cpu_usage_pct as u64 >= max_cpu_pct);
        let mem_over = state
            .latest_system
            .as_ref()
            .is_some_and(|m| m.memory_usage_pct as u64 >= max_memory_pct);

        if cpu_over || mem_over {
            state.consecutive_pressure += 1;
            let n = state.consecutive_pressure;
            // Fibonacci-ish backoff: 1, 2, 3, 5, 8, 13, 21, 30 (capped at 30s)
            let secs = fib_backoff(n).min(30);
            warn!(
                cpu_over,
                mem_over,
                consecutive = n,
                backoff_secs = secs,
                "Resource pressure detected"
            );
            Some(Duration::from_secs(secs))
        } else {
            if state.consecutive_pressure > 0 {
                debug!(
                    consecutive_was = state.consecutive_pressure,
                    "Resource pressure relieved"
                );
            }
            state.consecutive_pressure = 0;
            None
        }
    }

    /// Spawn a background task that refreshes system metrics every `interval` and
    /// broadcasts them over WebSocket.
    pub fn spawn_collector(
        &self,
        interval: Duration,
        broadcaster: Broadcaster,
        backend: MetricsBackend,
    ) {
        let monitor = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(interval);
            loop {
                tick.tick().await;

                match &backend {
                    #[cfg(feature = "docker")]
                    MetricsBackend::Docker(docker) => {
                        monitor.refresh_system().await;
                        collect_docker_stats(docker, &monitor).await;
                    }
                    #[cfg(feature = "k8s")]
                    MetricsBackend::Kubernetes(client) => {
                        monitor.refresh_k8s_system(client).await;
                        monitor.collect_k8s_agent_stats(client).await;
                    }
                    MetricsBackend::None => {
                        monitor.refresh_system().await;
                    }
                }

                // Broadcast to dashboard
                if let Some(snapshot) = monitor.snapshot().await {
                    let _ = broadcaster.send(WsEvent::ResourceMetrics {
                        system_cpu_pct: snapshot.system.cpu_usage_pct,
                        system_memory_pct: snapshot.system.memory_usage_pct,
                        system_memory_used_mb: snapshot.system.memory_used_mb,
                        system_memory_total_mb: snapshot.system.memory_total_mb,
                        agents: snapshot
                            .agents
                            .into_iter()
                            .map(|a| AgentResourceSnapshot {
                                agent_id: a.agent_id,
                                cpu_pct: a.cpu_usage_pct,
                                memory_mb: a.memory_used_mb,
                            })
                            .collect(),
                        timestamp: snapshot.system.timestamp,
                    });
                }
            }
        });
    }
}

// ── K8s metrics API types ────────────────────────────────────────────────────

#[cfg(feature = "k8s")]
#[derive(Debug, Deserialize)]
struct K8sNodeMetricsList {
    items: Vec<K8sNodeMetrics>,
}

#[cfg(feature = "k8s")]
#[derive(Debug, Deserialize)]
struct K8sNodeMetrics {
    usage: K8sResourceUsage,
}

#[cfg(feature = "k8s")]
#[derive(Debug, Deserialize)]
struct K8sPodMetricsList {
    items: Vec<K8sPodMetrics>,
}

#[cfg(feature = "k8s")]
#[derive(Debug, Deserialize)]
struct K8sPodMetrics {
    metadata: Option<K8sObjectMeta>,
    containers: Vec<K8sContainerMetrics>,
}

#[cfg(feature = "k8s")]
#[derive(Debug, Deserialize)]
struct K8sObjectMeta {
    name: Option<String>,
}

#[cfg(feature = "k8s")]
#[derive(Debug, Deserialize)]
struct K8sContainerMetrics {
    usage: K8sResourceUsage,
}

#[cfg(feature = "k8s")]
#[derive(Debug, Deserialize)]
struct K8sResourceUsage {
    cpu: String,
    memory: String,
}

/// Parse K8s CPU quantity (e.g., "250m", "1", "100n") → nanocores.
#[cfg(feature = "k8s")]
fn parse_k8s_cpu(s: &str) -> u64 {
    if let Some(millis) = s.strip_suffix('m') {
        millis.parse::<u64>().unwrap_or(0) * 1_000_000
    } else if let Some(nanos) = s.strip_suffix('n') {
        nanos.parse::<u64>().unwrap_or(0)
    } else if let Some(micros) = s.strip_suffix('u') {
        micros.parse::<u64>().unwrap_or(0) * 1_000
    } else {
        // Whole cores
        s.parse::<u64>().unwrap_or(0) * 1_000_000_000
    }
}

/// Parse K8s memory quantity (e.g., "512Mi", "1Gi", "1024Ki") → bytes.
#[cfg(feature = "k8s")]
fn parse_k8s_memory(s: &str) -> u64 {
    if let Some(gi) = s.strip_suffix("Gi") {
        gi.parse::<u64>().unwrap_or(0) * 1024 * 1024 * 1024
    } else if let Some(mi) = s.strip_suffix("Mi") {
        mi.parse::<u64>().unwrap_or(0) * 1024 * 1024
    } else if let Some(ki) = s.strip_suffix("Ki") {
        ki.parse::<u64>().unwrap_or(0) * 1024
    } else if let Some(g) = s.strip_suffix('G') {
        g.parse::<u64>().unwrap_or(0) * 1_000_000_000
    } else if let Some(m) = s.strip_suffix('M') {
        m.parse::<u64>().unwrap_or(0) * 1_000_000
    } else if let Some(k) = s.strip_suffix('K') {
        k.parse::<u64>().unwrap_or(0) * 1_000
    } else {
        // Plain bytes
        s.parse::<u64>().unwrap_or(0)
    }
}

// ── Docker metrics ───────────────────────────────────────────────────────────

/// Fibonacci-style backoff: 1, 2, 3, 5, 8, 13, 21, ...
fn fib_backoff(n: u32) -> u64 {
    if n <= 1 {
        return 1;
    }
    let (mut a, mut b) = (1u64, 2u64);
    for _ in 2..n {
        let next = a.saturating_add(b);
        a = b;
        b = next;
    }
    b
}

/// Query Docker for container stats of clutter-agent-* containers.
#[cfg(feature = "docker")]
async fn collect_docker_stats(docker: &bollard::Docker, monitor: &ResourceMonitor) {
    use bollard::container::ListContainersOptions;
    use futures_util::StreamExt;

    let opts = ListContainersOptions::<String> {
        filters: HashMap::from([("name".to_string(), vec!["clutter-agent-".to_string()])]),
        ..Default::default()
    };

    let containers = match docker.list_containers(Some(opts)).await {
        Ok(c) => c,
        Err(_) => return,
    };

    for container in containers {
        let names = container.names.unwrap_or_default();
        let name = names
            .first()
            .map(|n| n.trim_start_matches('/'))
            .unwrap_or("unknown");

        // Extract agent_id from container name (e.g., "clutter-agent-1" → "agent-1")
        let agent_id = name.strip_prefix("clutter-").unwrap_or(name).to_string();

        let container_id = match container.id {
            Some(ref id) => id.clone(),
            None => continue,
        };

        // Get a single stats snapshot (stream: false equivalent — take first item)
        let mut stream = docker.stats(
            &container_id,
            Some(bollard::container::StatsOptions {
                stream: false,
                one_shot: true,
            }),
        );

        if let Some(Ok(stats)) = stream.next().await {
            let cpu_pct = calculate_cpu_pct(&stats);
            let memory_mb = stats.memory_stats.usage.unwrap_or(0) / (1024 * 1024);
            monitor.update_agent(&agent_id, cpu_pct, memory_mb).await;
        }
    }
}

/// Calculate CPU % from Docker stats (delta-based).
#[cfg(feature = "docker")]
fn calculate_cpu_pct(stats: &bollard::container::Stats) -> f32 {
    let cpu_delta = stats.cpu_stats.cpu_usage.total_usage as f64
        - stats.precpu_stats.cpu_usage.total_usage as f64;
    let system_delta = stats.cpu_stats.system_cpu_usage.unwrap_or(0) as f64
        - stats.precpu_stats.system_cpu_usage.unwrap_or(0) as f64;
    let num_cpus = stats.cpu_stats.online_cpus.unwrap_or(1) as f64;

    if system_delta > 0.0 && cpu_delta >= 0.0 {
        ((cpu_delta / system_delta) * num_cpus * 100.0) as f32
    } else {
        0.0
    }
}

/// Serializable agent resource info for WsEvent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentResourceSnapshot {
    pub agent_id: String,
    pub cpu_pct: f32,
    pub memory_mb: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fib_backoff() {
        assert_eq!(fib_backoff(1), 1);
        assert_eq!(fib_backoff(2), 2);
        assert_eq!(fib_backoff(3), 3);
        assert_eq!(fib_backoff(4), 5);
        assert_eq!(fib_backoff(5), 8);
        assert_eq!(fib_backoff(6), 13);
        assert_eq!(fib_backoff(7), 21);
    }

    #[cfg(feature = "k8s")]
    #[test]
    fn test_parse_k8s_cpu() {
        assert_eq!(parse_k8s_cpu("250m"), 250_000_000);
        assert_eq!(parse_k8s_cpu("1"), 1_000_000_000);
        assert_eq!(parse_k8s_cpu("100n"), 100);
        assert_eq!(parse_k8s_cpu("500u"), 500_000);
    }

    #[cfg(feature = "k8s")]
    #[test]
    fn test_parse_k8s_memory() {
        assert_eq!(parse_k8s_memory("512Mi"), 512 * 1024 * 1024);
        assert_eq!(parse_k8s_memory("1Gi"), 1024 * 1024 * 1024);
        assert_eq!(parse_k8s_memory("1024Ki"), 1024 * 1024);
        assert_eq!(parse_k8s_memory("1000000"), 1_000_000);
    }

    #[tokio::test]
    async fn test_monitor_snapshot() {
        let monitor = ResourceMonitor::new();
        monitor.refresh_system().await;
        let snap = monitor.snapshot().await;
        assert!(snap.is_some());
        let snap = snap.unwrap();
        assert!(snap.system.memory_total_mb > 0);
    }

    #[tokio::test]
    async fn test_agent_metrics() {
        let monitor = ResourceMonitor::new();
        monitor.update_agent("agent-1", 45.0, 512).await;
        monitor.update_agent("agent-2", 30.0, 256).await;
        monitor.refresh_system().await;

        let snap = monitor.snapshot().await.unwrap();
        assert_eq!(snap.agents.len(), 2);

        monitor.remove_agent("agent-1").await;
        let snap = monitor.snapshot().await.unwrap();
        assert_eq!(snap.agents.len(), 1);
    }

    #[tokio::test]
    async fn test_pressure_backoff() {
        let monitor = ResourceMonitor::new();
        // Force high CPU reading
        {
            let mut state = monitor.inner.write().await;
            state.latest_system = Some(SystemMetrics {
                cpu_usage_pct: 95.0,
                memory_used_mb: 8000,
                memory_total_mb: 16000,
                memory_usage_pct: 50.0,
                timestamp: chrono::Utc::now().to_rfc3339(),
            });
        }

        // First pressure → 1s backoff
        let d = monitor.check_pressure(80, 90).await;
        assert!(d.is_some());
        assert_eq!(d.unwrap().as_secs(), 1);

        // Second → 2s
        let d = monitor.check_pressure(80, 90).await.unwrap();
        assert_eq!(d.as_secs(), 2);

        // Third → 3s
        let d = monitor.check_pressure(80, 90).await.unwrap();
        assert_eq!(d.as_secs(), 3);
    }
}
