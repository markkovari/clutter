# Phase 4 — Optimization & Scale

**Goal**: Make the system resource-aware, reduce redundant build work, and optionally scale to Kubernetes across bare metal nodes.

**Estimated effort**: TBD (depends on phase 3 findings)

## Planned work

### Build cache optimization
- Shared cargo/npm/dotnet cache volumes mounted across all agent containers
- Reduces cold start time significantly for 5–10 parallel agents
- Monitor cache hit rates

### Resource-aware scheduling
- Control plane tracks CPU/memory per agent container
- Task dispatcher respects resource headroom — target ~75–80% utilization
- Horizontal scaling: spin up more agent containers when capacity available

### Kubernetes migration (optional)
- Control plane runs as a Kubernetes deployment
- Agents run as Jobs or Pods in isolated namespaces
- Network policies enforce isolation between agent namespaces
- Works across multiple bare metal nodes (Mac Mini M4, MacBook Pro M2 Max, Raspberry Pi)
- Horizontal Pod Autoscaler on embedder service

### Embedder scaling
- Current: single embedder instance, NATS queue, batched writes
- If throughput becomes a bottleneck: HPA on embedder deployment in Kubernetes
- Monitor batch queue depth as leading indicator

### Dashboard enhancements
- Resource utilization graphs per agent
- Cost/time estimates per task
- Historical trend: which types of tasks fail most often
- Agent performance comparison

## Migration path

Docker Compose → single-node Kubernetes (k3s on Mac Mini) → multi-node cluster with bare metal nodes joined via Tailscale mesh

## Definition of done

- System runs at 75–80% resource utilization without degradation
- Build cache reduces agent cold start by >50%
- Kubernetes deployment works across at least 2 nodes