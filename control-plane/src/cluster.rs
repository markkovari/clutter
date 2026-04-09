//! Cluster information — node capacity, running agents, schedulable slots.

#[cfg(feature = "k8s")]
use anyhow::Context;
use anyhow::Result;
use serde::Serialize;

/// Agent resource requirements (conservative defaults).
const AGENT_CPU_MILLICORES: u64 = 500; // 0.5 core per agent
const AGENT_MEMORY_MB: u64 = 512; // 512 MB per agent

/// Full cluster snapshot returned by the API.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ClusterInfo {
    pub backend: String,
    pub nodes: Vec<NodeInfo>,
    pub totals: ClusterTotals,
    pub agents: Vec<AgentJobInfo>,
    pub schedulable_slots: u64,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct NodeInfo {
    pub name: String,
    pub status: String,
    pub cpu_capacity: u64,    // millicores
    pub cpu_allocatable: u64, // millicores
    pub memory_capacity_mb: u64,
    pub memory_allocatable_mb: u64,
    pub roles: Vec<String>,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ClusterTotals {
    pub node_count: usize,
    pub nodes_ready: usize,
    pub cpu_capacity: u64,
    pub cpu_allocatable: u64,
    pub memory_capacity_mb: u64,
    pub memory_allocatable_mb: u64,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct AgentJobInfo {
    pub name: String,
    pub namespace: String,
    pub status: String,
    pub agent_id: String,
    pub task_id: String,
    pub started_at: Option<String>,
}

/// Collect cluster info from Kubernetes API.
#[cfg(feature = "k8s")]
pub async fn get_cluster_info_k8s() -> Result<ClusterInfo> {
    let client = kube::Client::try_default()
        .await
        .context("Failed to connect to K8s cluster")?;

    // ── Nodes ────────────────────────────────────────────────────────────
    let nodes_api: kube::Api<k8s_openapi::api::core::v1::Node> = kube::Api::all(client.clone());
    let node_list = nodes_api
        .list(&Default::default())
        .await
        .context("Failed to list nodes")?;

    let mut nodes = Vec::new();
    let mut totals = ClusterTotals {
        node_count: 0,
        nodes_ready: 0,
        cpu_capacity: 0,
        cpu_allocatable: 0,
        memory_capacity_mb: 0,
        memory_allocatable_mb: 0,
    };

    for node in &node_list.items {
        let meta = node.metadata.clone();
        let name = meta.name.unwrap_or_else(|| "unknown".into());
        let labels = meta.labels.unwrap_or_default();

        let status_obj = node.status.as_ref();
        let conditions = status_obj
            .and_then(|s| s.conditions.as_ref())
            .cloned()
            .unwrap_or_default();
        let is_ready = conditions
            .iter()
            .any(|c| c.type_ == "Ready" && c.status == "True");
        let status_str = if is_ready { "Ready" } else { "NotReady" };

        let roles: Vec<String> = labels
            .iter()
            .filter(|(k, _)| k.starts_with("node-role.kubernetes.io/"))
            .map(|(k, _)| {
                k.strip_prefix("node-role.kubernetes.io/")
                    .unwrap_or(k)
                    .to_string()
            })
            .collect();

        let version = status_obj
            .and_then(|s| s.node_info.as_ref())
            .map(|i| i.kubelet_version.clone())
            .unwrap_or_default();

        let capacity = node
            .status
            .as_ref()
            .and_then(|s| s.capacity.as_ref())
            .cloned()
            .unwrap_or_default();
        let allocatable = node
            .status
            .as_ref()
            .and_then(|s| s.allocatable.as_ref())
            .cloned()
            .unwrap_or_default();

        let cpu_cap = parse_cpu(capacity.get("cpu"));
        let cpu_alloc = parse_cpu(allocatable.get("cpu"));
        let mem_cap = parse_memory_mb(capacity.get("memory"));
        let mem_alloc = parse_memory_mb(allocatable.get("memory"));

        totals.node_count += 1;
        if is_ready {
            totals.nodes_ready += 1;
        }
        totals.cpu_capacity += cpu_cap;
        totals.cpu_allocatable += cpu_alloc;
        totals.memory_capacity_mb += mem_cap;
        totals.memory_allocatable_mb += mem_alloc;

        nodes.push(NodeInfo {
            name,
            status: status_str.to_string(),
            cpu_capacity: cpu_cap,
            cpu_allocatable: cpu_alloc,
            memory_capacity_mb: mem_cap,
            memory_allocatable_mb: mem_alloc,
            roles,
            version,
        });
    }

    // ── Agent jobs/pods ──────────────────────────────────────────────────
    let jobs_api: kube::Api<k8s_openapi::api::batch::v1::Job> = kube::Api::all(client.clone());
    let job_items = match jobs_api
        .list(&kube::api::ListParams::default().labels("app.kubernetes.io/part-of=clutter"))
        .await
    {
        Ok(list) => list.items,
        Err(_) => Vec::new(),
    };

    let mut agents = Vec::new();
    for job in &job_items {
        let meta = job.metadata.clone();
        let name = meta.name.unwrap_or_default();
        let namespace = meta.namespace.unwrap_or_default();
        let labels = meta.labels.unwrap_or_default();

        let status = job.status.as_ref();
        let status_str = if status.and_then(|s| s.succeeded).unwrap_or(0) > 0 {
            "succeeded"
        } else if status.and_then(|s| s.failed).unwrap_or(0) > 0 {
            "failed"
        } else if status.and_then(|s| s.active).unwrap_or(0) > 0 {
            "running"
        } else {
            "pending"
        };

        let started_at = status
            .and_then(|s| s.start_time.as_ref())
            .map(|t| t.0.to_rfc3339());

        agents.push(AgentJobInfo {
            name,
            namespace,
            status: status_str.to_string(),
            agent_id: labels.get("clutter/agent-id").cloned().unwrap_or_default(),
            task_id: labels.get("clutter/task-id").cloned().unwrap_or_default(),
            started_at,
        });
    }

    let running_agents = agents.iter().filter(|a| a.status == "running").count() as u64;

    // ── Schedulable slots ────────────────────────────────────────────────
    let cpu_slots = totals.cpu_allocatable / AGENT_CPU_MILLICORES;
    let mem_slots = totals.memory_allocatable_mb / AGENT_MEMORY_MB;
    let max_slots = cpu_slots.min(mem_slots);
    let schedulable = max_slots.saturating_sub(running_agents);

    Ok(ClusterInfo {
        backend: "k8s".into(),
        nodes,
        totals,
        agents,
        schedulable_slots: schedulable,
    })
}

/// Collect cluster info from Docker (simpler — just host info + containers).
#[cfg(feature = "docker")]
pub async fn get_cluster_info_docker() -> Result<ClusterInfo> {
    let sys = sysinfo::System::new_all();

    let cpu_total = (sys.cpus().len() as u64) * 1000; // millicores
    let mem_total = sys.total_memory() / (1024 * 1024); // MB
    let mem_used = sys.used_memory() / (1024 * 1024);

    let node = NodeInfo {
        name: hostname().unwrap_or_else(|| "localhost".into()),
        status: "Ready".into(),
        cpu_capacity: cpu_total,
        cpu_allocatable: cpu_total,
        memory_capacity_mb: mem_total,
        memory_allocatable_mb: mem_total - mem_used,
        roles: vec!["docker-host".into()],
        version: "docker".into(),
    };

    // Count running agent containers
    let mut agents = Vec::new();
    if let Ok(docker) = bollard::Docker::connect_with_local_defaults() {
        use bollard::container::ListContainersOptions;
        use std::collections::HashMap;

        let opts = ListContainersOptions::<String> {
            filters: HashMap::from([("name".into(), vec!["clutter-agent-".into()])]),
            ..Default::default()
        };

        if let Ok(containers) = docker.list_containers(Some(opts)).await {
            for c in containers {
                let name = c
                    .names
                    .as_ref()
                    .and_then(|n| n.first())
                    .map(|n| n.trim_start_matches('/').to_string())
                    .unwrap_or_default();
                let agent_id = name.strip_prefix("clutter-").unwrap_or(&name).to_string();

                agents.push(AgentJobInfo {
                    name: name.clone(),
                    namespace: "docker".into(),
                    status: c.state.unwrap_or_else(|| "unknown".into()),
                    agent_id,
                    task_id: String::new(),
                    started_at: c.created.map(|t| {
                        chrono::DateTime::from_timestamp(t, 0)
                            .map(|dt| dt.to_rfc3339())
                            .unwrap_or_default()
                    }),
                });
            }
        }
    }

    let running = agents.iter().filter(|a| a.status == "running").count() as u64;
    let cpu_slots = cpu_total / AGENT_CPU_MILLICORES;
    let mem_slots = (mem_total - mem_used) / AGENT_MEMORY_MB;
    let schedulable = cpu_slots.min(mem_slots).saturating_sub(running);

    Ok(ClusterInfo {
        backend: "docker".into(),
        nodes: vec![node],
        totals: ClusterTotals {
            node_count: 1,
            nodes_ready: 1,
            cpu_capacity: cpu_total,
            cpu_allocatable: cpu_total,
            memory_capacity_mb: mem_total,
            memory_allocatable_mb: mem_total - mem_used,
        },
        agents,
        schedulable_slots: schedulable,
    })
}

fn hostname() -> Option<String> {
    std::process::Command::new("hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

#[cfg(feature = "k8s")]
fn parse_cpu(qty: Option<&k8s_openapi::apimachinery::pkg::api::resource::Quantity>) -> u64 {
    let s = match qty {
        Some(q) => &q.0,
        None => return 0,
    };
    if let Some(m) = s.strip_suffix('m') {
        m.parse::<u64>().unwrap_or(0)
    } else if let Some(n) = s.strip_suffix('n') {
        n.parse::<u64>().unwrap_or(0) / 1_000_000
    } else {
        // Whole cores
        s.parse::<u64>().unwrap_or(0) * 1000
    }
}

#[cfg(feature = "k8s")]
fn parse_memory_mb(qty: Option<&k8s_openapi::apimachinery::pkg::api::resource::Quantity>) -> u64 {
    let s = match qty {
        Some(q) => &q.0,
        None => return 0,
    };
    if let Some(gi) = s.strip_suffix("Gi") {
        gi.parse::<u64>().unwrap_or(0) * 1024
    } else if let Some(mi) = s.strip_suffix("Mi") {
        mi.parse::<u64>().unwrap_or(0)
    } else if let Some(ki) = s.strip_suffix("Ki") {
        ki.parse::<u64>().unwrap_or(0) / 1024
    } else if let Some(g) = s.strip_suffix('G') {
        g.parse::<u64>().unwrap_or(0) * 1000 / 1024 * 1024
    } else if let Some(m) = s.strip_suffix('M') {
        m.parse::<u64>().unwrap_or(0)
    } else {
        // Bytes
        s.parse::<u64>().unwrap_or(0) / (1024 * 1024)
    }
}
