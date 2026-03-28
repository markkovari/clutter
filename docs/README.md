# Parallel Agent Orchestration System

Run multiple Claude sessions in parallel — each with its own isolated K8s namespace (databases, frontend, backend, Helm tests) — coordinated by a central control plane. Agents share knowledge, avoid duplicate work, stream conversation logs to a live dashboard, and raise PRs automatically.

## Architecture Overview

```mermaid
graph TD
    subgraph CP["Control Plane (Rust / Axum)"]
        TQ["Task Queue (SurrealDB)"]
        EB["Event Bus (NATS JetStream)"]
        KL["Knowledge Layer (SurrealDB + vector embeddings)"]
        DASH["Dashboard (React + WebSocket)"]
        K8S["K8s Namespace Provisioner (kube-rs)"]
    end

    subgraph Agents["Agent Pods (airgapped K8s namespaces)"]
        A1["Agent 1: clone → build → helm test → claude fix → PR"]
        A2["Agent 2: same loop, different task"]
        AN["Agent N"]
    end

    CP --> Agents
```

## Tech Stack

| Component | Technology |
|-----------|-----------|
| Control plane | Rust (Axum 0.7, tokio, kube-rs 0.97) |
| Dashboard | TypeScript / React 18 / Vite (WebSocket live) |
| Event bus | NATS JetStream |
| Storage | SurrealDB v2 (structured + vector) |
| Embedder | Python 3.12 async (nats-py, httpx, surrealdb) |
| Orchestration | Helm 3 (app charts + system chart) |
| K8s | OrbStack local / k3s / EKS (same Helm chart) |
| Agent brain | `claude` CLI (`@anthropic-ai/claude-code`) |
| PR creation | `gh` CLI (pre-authenticated) |

## Phases

| Phase | Status | Description |
|-------|--------|-------------|
| [Phase 1](./PHASE_1.md) | Done | Single agent, local Docker, file-based state |
| [Phase 2](./PHASE_2.md) | Done | NATS event streaming, SurrealDB persistence |
| [Phase 3](./PHASE_3.md) | Done | Multi-agent swarm, K8s namespaces, live dashboard, embedder |
| [Phase 4](./PHASE_4.md) | Partial | CPU ceiling, build cache; ConfigMap/Secret injection pending |

## Quickstart (local)

```bash
# 1. Start backing services
docker compose up -d

# 2. Control plane (with NATS subscriber for live dashboard events)
cd control-plane
cargo run -- serve --nats-url nats://localhost:4222

# 3. Embedder
cd embedder && pip install -r requirements.txt && python embedder.py

# 4. Dashboard UI
cd dashboard && npm install && npm run dev
# → http://localhost:5173

# 5. Add tasks and start a swarm
cargo run -- tasks add "fix failing karma tests"
cargo run -- tasks add "add input validation to the form"
cargo run -- swarm \
  --repo https://github.com/markkovari/ngrx-todo \
  --agents 2 \
  --nats-url nats://localhost:4222
```

## Quickstart (OrbStack K8s)

```bash
# Build images
docker build -t clutter-control-plane ./control-plane
docker build -t clutter-dashboard     ./dashboard
docker build -t clutter-embedder      ./embedder

# Deploy
helm upgrade --install clutter ./helm/clutter \
  -f helm/values/clutter-orbstack.yaml \
  --set surrealdb.password=dev

# Access
kubectl port-forward svc/clutter-control-plane 3001:80 &
kubectl port-forward svc/clutter-dashboard     8080:80 &
open http://localhost:8080
```

## Documentation

- [Architecture](./ARCHITECTURE.md) — Component diagrams, data flows, K8s isolation model
- [Glossary](./GLOSSARY.md) — Authoritative term definitions
- [Orchestration Spec](./ORCHESTRATION_SPEC.md) — `orchestration.toml` schema
- [Contributing](./CONTRIBUTING.md) — Branch naming, commit style, PR flow
- Architecture Decision Records:
  - [ADR-001: Rust Control Plane](./adr/001-rust-control-plane.md)
  - [ADR-002: SurrealDB over PostgreSQL](./adr/002-surrealdb-over-postgres.md)
  - [ADR-003: NATS Event Bus](./adr/003-nats-event-bus.md)
  - [ADR-004: Docker Isolation](./adr/004-docker-isolation.md)
  - [ADR-005: Monorepo Pattern](./adr/005-monorepo-pattern.md)
  - [ADR-006: File State before Events](./adr/006-file-state-before-events.md)
