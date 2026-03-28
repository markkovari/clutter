# Clutter

Multi-agent orchestration system that parallelizes code changes across monorepos using AI agents. Each agent runs in an isolated container with its own workspace, executes a defined pipeline of build/test steps, and reports results back through an event-driven architecture.

## Architecture

```
┌─────────────────────────────────────────────────────────┐
│                    Control Plane (Rust/Axum)             │
│   ┌────────────┐  ┌──────────┐  ┌───────────────────┐  │
│   │ Swarm      │  │  NATS    │  │ Dashboard API     │  │
│   │ Worker     │  │  Sub     │  │ HTTP + WebSocket  │  │
│   └─────┬──────┘  └────┬─────┘  └────────┬──────────┘  │
│         │              │                  │              │
└─────────┼──────────────┼──────────────────┼──────────────┘
          │              │                  │
    K8s / Docker         │                  │ WebSocket
          │              │                  │
   ┌──────┴───────┐  ┌───┴────┐   ┌────────┴─────────┐
   │ Agent Pods   │  │  NATS  │   │    Dashboard     │
   │ (isolated)   │  │JetStrm │   │  (React + Vite)  │
   └──────────────┘  └───┬────┘   └──────────────────┘
                         │
              ┌──────────┼──────────┐
              │          │          │
        ┌─────┴───┐ ┌───┴─────┐ ┌─┴──────────┐
        │SurrealDB│ │Embedder │ │ Knowledge  │
        │         │ │ (Rust)  │ │ (vectors)  │
        └─────────┘ └─────────┘ └────────────┘
```

The **control plane** is a Rust binary (Axum) that manages the full agent lifecycle: provisioning isolated namespaces, distributing tasks from a queue, subscribing to NATS events, persisting state in SurrealDB, and pushing real-time updates to the dashboard over WebSocket.

**Agents** are ephemeral containers that each clone the target repo, execute pipeline steps, and publish structured events to NATS. They operate independently with no direct inter-agent communication -- all coordination flows through the control plane.

The **embedder** service converts agent conversation chunks and task results into vector embeddings stored in SurrealDB, enabling semantic search across agent history (the knowledge layer). It subscribes to NATS events and calls an external embedding API to generate vectors.

## Components

| Component | Tech | Path | Purpose |
|-----------|------|------|---------|
| Control Plane | Rust, Axum, SurrealDB, NATS, kube-rs | `control-plane/` | Orchestration, task queue, API, WebSocket |
| Agent Runner | Rust | `agent-runner/` | In-container agent lifecycle and event reporting |
| Agent Image | Docker | `agent-image/` | Base container image with Claude CLI and tooling |
| Dashboard | React, Vite, Tailwind, shadcn/ui | `apps/dashboard/` | Real-time monitoring UI |
| Shared Types | TypeScript | `packages/types/` | Type definitions shared across frontend packages |
| Shared UI | React, shadcn/ui | `packages/ui/` | Reusable UI component library |
| Embedder | Rust | `embedder/` | Text-to-vector embedding service |
| Helm Charts | Helm | `helm/` | Kubernetes deployment manifests |

## Tech Stack

**Backend**: Rust (2024 edition), Axum, Tokio, SurrealDB, NATS JetStream, kube-rs, Bollard (Docker API)

**Frontend**: TypeScript, React, Vite, Tailwind CSS, shadcn/ui, React Query, Turborepo + pnpm workspaces

**Infrastructure**: Docker, Kubernetes (k8s-openapi v1.31), Helm, NetworkPolicy-based isolation

## Agent Isolation

Each agent runs in its own namespace (K8s) or network namespace (Docker) with:

- Dedicated filesystem workspace at `/workspace/repo/`
- NetworkPolicy restricting traffic to kube-dns, HTTPS egress, and the clutter-system namespace
- Own ServiceAccount, Role, and RoleBinding
- No shared volumes between agents (except build caches)

## Task Lifecycle

```
POST /api/tasks ─► SurrealDB ─► Swarm worker claims (atomic tx)
    ─► Provision agent namespace ─► Agent runs pipeline
    ─► NATS events ─► SurrealDB + WebSocket ─► Dashboard
```

Tasks follow the state machine: `open → claimed → in_progress → done | failed`. Agents claim tasks atomically via SurrealDB transactions -- first claim wins, others move on.

## Getting Started

### Prerequisites

- Docker and Docker Compose
- Rust toolchain (2024 edition)
- Node.js, pnpm 9.x

### Run Infrastructure

```bash
docker compose up -d    # Starts NATS + SurrealDB
```

### Build the Agent Image

```bash
docker compose --profile build build
```

### Run the Control Plane

```bash
cd control-plane
cargo run
```

### Run the Dashboard

```bash
pnpm install
pnpm dev
```

## Project Structure

```
clutter/
├── control-plane/       # Rust orchestrator (Axum + SurrealDB + NATS + K8s)
├── agent-runner/        # Rust agent lifecycle binary
├── agent-image/         # Docker image for agent containers
├── apps/
│   └── dashboard/       # React + Vite monitoring dashboard
├── packages/
│   ├── types/           # Shared TypeScript types
│   └── ui/              # Shared shadcn/ui components
├── embedder/            # Rust vector embedding service
├── helm/                # Kubernetes Helm charts
├── features/            # Gherkin feature specs
└── docs/                # Architecture docs, ADRs, glossary
```

## Documentation

- [Architecture](docs/ARCHITECTURE.md) -- component diagrams, data flows, isolation model
- [Glossary](docs/GLOSSARY.md) -- authoritative term definitions
- [Orchestration Spec](docs/ORCHESTRATION_SPEC.md) -- pipeline configuration schema
- [Conventions](CONVENTIONS.md) -- commit style, branch naming, code standards
