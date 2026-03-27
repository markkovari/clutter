# Phase 4 — Optimization & Scale

**Status**: PARTIALLY IMPLEMENTED

## What's implemented

- **CPU-ceiling scheduling**: control plane reads `/proc/stat`, withholds new task claims when CPU usage exceeds configurable threshold (`--max-cpu-pct`, default 80)
- **Build cache volumes**: `docker-compose.yml` defines named volumes `cargo-cache` and `npm-cache`; agent containers can mount these for cross-run cache reuse
- **K8s deployment**: full Helm chart (`helm/clutter/`) deploying control-plane + NATS + SurrealDB + embedder + dashboard; NetworkPolicy isolation per agent namespace

## Remaining work

### ConfigMap / Secret injection (next priority)

Agent containers currently receive all env vars as plain Docker env. This should move to K8s ConfigMaps (non-sensitive config) and Secrets (API keys, tokens) so:
- Values can be changed without rebuilding images
- Secrets aren't visible in `docker inspect` or pod specs
- App Helm charts can declare what they need; control plane creates the ConfigMap before deploying

See [the issue tracked in PHASE_3](./PHASE_3.md) — this is being addressed next.

### Resource-aware scheduling improvements

- Currently only CPU ceiling from `/proc/stat` (Linux only, no-op on macOS)
- Needs: per-container memory tracking via Docker stats API / K8s resource metrics
- Desired: Fibonacci back-off when resources are constrained, not hard-stop

### Embedder scaling

- Current: single instance, sequential NATS message processing
- K8s: scale embedder replicas independently; NATS queue groups provide load balancing
- Monitor queue depth as leading indicator for autoscaling trigger

### Dashboard enhancements

- Resource utilization graphs per agent (CPU %, memory MB over time)
- Knowledge layer search panel (semantic query from UI)
- Kill/restart individual agent from dashboard
- Historical trend charts: task failure rate, average iterations to pass

### Multi-node cluster

```
Single OrbStack K8s
    └─► k3s on Mac Mini M4 (primary)
            └─► worker nodes joined via Tailscale mesh
                    ├─ MacBook Pro M2 Max
                    └─ Raspberry Pi 5 (CI overflow)
```

HPA on embedder deployment based on NATS queue depth (custom metrics via KEDA).

## Migration path

```
Phase 1-2          Phase 3              Phase 4
──────────         ──────────           ──────────
Docker local       OrbStack K8s         k3s multi-node
File state         NATS + SurrealDB     HPA + KEDA
Manual poll        Event-driven WS      Resource-aware + KEDA
No cache           Named volumes        Shared PVC cache
Plain env          ConfigMap + Secret   Vault / ESO
```

## Definition of done

- [ ] All env config in ConfigMaps; all secrets in K8s Secrets
- [ ] Build cache reduces agent cold start by >50% (measured)
- [ ] Embedder scales horizontally with NATS queue groups
- [ ] Dashboard shows per-agent resource utilization graphs
- [ ] System runs at 75-80% utilization without degradation across 2+ nodes
