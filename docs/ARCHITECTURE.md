# Architecture

This document describes the system's components, interactions, data flows, and isolation model. For term definitions, see [GLOSSARY.md](./GLOSSARY.md). For rationale behind technology choices, see the [ADRs](./adr/).

## Component Diagram

```
┌──────────────────────────────────────────────────────────────┐
│                 clutter-system namespace (K8s)               │
│                                                              │
│  ┌───────────────────────────────────────────────────────┐   │
│  │            Control Plane (Rust / Axum)                 │   │
│  │                                                       │   │
│  │  ┌──────────┐  ┌──────────┐  ┌─────────────────────┐ │   │
│  │  │  Swarm   │  │  NATS    │  │  Dashboard API       │ │   │
│  │  │  Worker  │  │  Sub     │  │  HTTP + WebSocket /ws│ │   │
│  │  └────┬─────┘  └────┬─────┘  └──────────┬──────────┘ │   │
│  │       │             │    broadcast chan   │            │   │
│  └───────┼─────────────┼────────────────────┼────────────┘   │
│          │             │                    │                 │
│    K8s API│             │                    │WebSocket        │
│          ▼             │                    ▼                 │
│  ┌──────────────┐      │            ┌──────────────┐         │
│  │  K8s Module  │      │            │  Dashboard   │         │
│  │  (kube-rs)   │      │            │  (nginx+Vite)│         │
│  └──────┬───────┘      │            └──────────────┘         │
│         │ creates ns   │                                      │
│         ▼              ▼                                      │
│  ┌──────────────┐  ┌──────────────┐  ┌──────────────┐       │
│  │   NATS       │  │  SurrealDB   │  │   Embedder   │       │
│  │  (JetStream) │  │  (RocksDB/   │  │  (Python)    │       │
│  │              │  │   memory)    │  │              │       │
│  └──────────────┘  └──────────────┘  └──────────────┘       │
└──────────────────────────────────────────────────────────────┘

         K8s provisions agent namespaces:

┌──────────────────────┐   ┌──────────────────────┐
│  clutter-agent-1     │   │  clutter-agent-2     │
│  ┌────────────────┐  │   │  ┌────────────────┐  │
│  │  Agent Pod     │  │   │  │  Agent Pod     │  │
│  │  (bash loop)   │  │   │  │  (bash loop)   │  │
│  │  claude CLI    │  │   │  │  claude CLI    │  │
│  │  helm / kubectl│  │   │  │  helm / kubectl│  │
│  └────────────────┘  │   │  └────────────────┘  │
│  NetworkPolicy:      │   │  NetworkPolicy:      │
│  deny-all except     │   │  deny-all except     │
│  kube-dns + HTTPS +  │   │  kube-dns + HTTPS +  │
│  clutter-system      │   │  clutter-system      │
└──────────────────────┘   └──────────────────────┘
```

## Agent State Machine

```
              ┌─────────────────────┐
              │                     │ (retry on transient failure)
              ▼                     │
┌──────────┐  ┌──────────┐  ┌──────────────┐  ┌────────┐
│ starting │─►│ cloning  │─►│   running    │─►│  done  │
└──────────┘  └──────────┘  └──────┬───────┘  └────────┘
                                   │
                    ┌──────────────┤
                    ▼              │
             ┌────────────┐        │
             │  claude fix│        │  (each test failure
             │  iteration │        │   invokes claude)
             └─────┬──────┘        │
                   │               │
                   └───────────────┘ (rebuild + redeploy)
                   │ (MAX_RETRIES exhausted)
                   ▼
              ┌─────────┐
              │  failed  │
              └──────────┘
```

## Data Flow

### Agent conversation → dashboard

```
Agent (bash)
  ├─► POST /api/conversation  ──► Broadcaster ──► /ws WebSocket ──► Browser
  └─► NATS agent.{id}.conversation
           └─► Embedder
                   ├─► chunk text
                   ├─► embed (Ollama / OpenAI)
                   └─► SurrealDB knowledge table
```

### Pipeline events → dashboard

```
Agent (bash)
  └─► NATS agent.{id}.pipeline
           └─► Control Plane NATS subscriber
                   ├─► SurrealDB events table
                   └─► Broadcaster ──► /ws WebSocket ──► Browser
```

### Task lifecycle

```
Operator / Dashboard
  └─► POST /api/tasks
          └─► SurrealDB tasks table
                  └─► Swarm worker polls, claims (atomic tx)
                          └─► K8s: provision namespace + deploy agent pod
                                  └─► Agent runs feedback loop
                                          └─► PATCH /api/tasks/:id (PR URL)
                                                  └─► SurrealDB update
                                                  └─► WsEvent::TaskUpdate
```

## K8s Isolation Model

Each agent namespace is provisioned by `k8s.rs` with:

| Resource | Purpose |
|----------|---------|
| `Namespace` | Isolation boundary |
| `ServiceAccount` | Agent pod identity |
| `Role` | get/list/watch/create/update/patch/delete for pods, deployments, services, configmaps, jobs, pvcs |
| `RoleBinding` | Binds Role to ServiceAccount |
| `NetworkPolicy` | Deny all ingress/egress except: kube-dns UDP 53, clutter-system namespace, HTTPS egress (TCP 443) |

## Filesystem Layout (Agent Pod)

```
/workspace/
├── state.json              # Agent status (read by control plane)
├── conversation.jsonl      # Append-only turn log
└── repo/                   # Cloned target repo
    └── <project files>

/charts/
└── clutter-app/            # Generic Helm chart for target app
```

## Scaling Path

```
Phase 1          Phase 2-3              Phase 4 (planned)
─────────        ──────────             ──────────────────
Single agent     OrbStack K8s           k3s multi-node
Local only       Single host            Multiple bare-metal nodes
File state       NATS + SurrealDB       HPA (KEDA) on embedder
Manual poll      Event-driven WS        Resource-aware + queue depth metrics
No cache         Named volumes          Shared PVC cache
Plain Docker     Airgapped K8s ns       Vault / ESO for secrets
```
