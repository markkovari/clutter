# Phase 3 — Multi-Agent Coordination

**Status**: IMPLEMENTED

## What this phase delivers

- Task queue in SurrealDB — agents pull via polling, claim with atomic transactions
- Work stealing: agents claim open tasks, mark `in_progress`, progress tracked per agent
- Isolated K8s namespaces per agent (Helm-deployed, airgapped with NetworkPolicy)
- Pre-work context check: agents query SurrealDB knowledge layer before starting
- Full autonomous feedback loop: `helm deploy → helm test → claude fix → rebuild → repeat`
- Agents commit to feature branches, push, create PRs via `gh` CLI automatically
- Live dashboard (React + WebSocket) showing per-agent conversation logs, task queue, failures
- Embedder service subscribes to NATS `agent.*.conversation`, chunks turns, embeds via Ollama or OpenAI, writes vectors to SurrealDB
- Conflict detection: control plane tracks touched files across concurrent agents, warns on overlap
- NATS pipeline events fan-out to WebSocket dashboard in real time

## Implemented components

### Control plane (`control-plane/`)

| Module | Responsibility |
|--------|---------------|
| `store.rs` | SurrealDB: events, tasks, knowledge, schema init |
| `tasks.rs` | `Task` struct, `TaskStatus` enum, atomic `claim_task` |
| `conflicts.rs` | File-level overlap detection between concurrent agents |
| `broadcast.rs` | tokio broadcast channel for WebSocket fan-out (`WsEvent` enum) |
| `dashboard.rs` | Axum HTTP + WebSocket: `/ws`, `/api/tasks`, `/api/events`, `/api/knowledge/search`, `/api/conversation` |
| `nats.rs` | Subscribe to `agent.*.pipeline` → store + broadcast over WebSocket |
| `k8s.rs` | Provision airgapped K8s namespaces: ServiceAccount, Role/RoleBinding, NetworkPolicy |
| `pr.rs` | `gh pr create` via `tokio::process::Command` |
| `main.rs` | `swarm` (parallel workers), `serve` (dashboard API), `tasks`, `knowledge`, `query` sub-commands |

### Agent image (`agent-image/`)

Full autonomous loop in `agent-runner.sh`:

```
clone repo
  └─ query knowledge layer (pre-context)
      └─ docker build
          └─ for i in 1..MAX_RETRIES:
              ├─ helm upgrade --install --wait
              ├─ helm test --logs
              ├─ if passed → break
              └─ claude fix (--print, --max-turns 20)
                  └─ docker rebuild
      └─ git commit + push
      └─ gh pr create
      └─ PATCH /api/tasks/:id  (reports PR URL to control plane)
```

Each conversation turn is streamed to:
- `POST /api/conversation` (control plane → WebSocket dashboard)
- `NATS agent.{id}.conversation` (embedder picks up for vectorisation)

### Embedder (`embedder/`)

Python async service:
- Subscribes to `agent.*.conversation` on NATS
- Chunks content (512 chars, 64 overlap)
- Embeds via Ollama `nomic-embed-text` with OpenAI `text-embedding-3-small` fallback
- Writes to SurrealDB `knowledge` table with optional `embedding` field

### Dashboard (`dashboard/`)

React + Vite, served via nginx. WebSocket to `/ws` for live events:
- Per-agent conversation log panel (chat-bubble view)
- Agent cards: current status, iteration, current step
- Task queue table with live status updates
- PR links when agents complete
- WS reconnect with exponential backoff

### Helm charts (`helm/`)

- `helm/clutter-app/` — generic app chart for target repos (Deployment, Service, test Job hook)
- `helm/clutter/` — system chart deploying full Clutter stack:
  - control-plane, SurrealDB (StatefulSet), NATS (subchart), embedder, dashboard
  - Ingress with WebSocket upgrade annotations
  - `values/clutter-orbstack.yaml` — ephemeral in-memory SurrealDB, ollama on host
  - `values/clutter-production.yaml` — RocksDB PVC, 2 replicas, EKS gp3

## K8s isolation model

```
┌─────────────────────────────────────────────┐
│  clutter-system namespace                    │
│  control-plane  NATS  SurrealDB  embedder    │
└──────────────────┬──────────────────────────┘
                   │ provisions
      ┌────────────┴──────────────┐
      │                           │
┌─────▼─────────┐        ┌────────▼──────────┐
│  clutter-agent-1        │  clutter-agent-2  │
│  NetworkPolicy:         │  NetworkPolicy:   │
│  deny all except        │  deny all except  │
│  kube-dns + HTTPS +     │  kube-dns + HTTPS │
│  clutter-system         │  + clutter-system │
└─────────────────┘       └───────────────────┘
```

Each agent namespace has a dedicated ServiceAccount + Role limited to pods, deployments, services, configmaps, jobs, persistentvolumeclaims.

## Running locally

```bash
# Start backing services
docker compose up -d     # NATS + SurrealDB

# Start control plane (with NATS subscriber + WebSocket)
cd control-plane
cargo run -- serve --nats-url nats://localhost:4222

# Start embedder
cd embedder
pip install -r requirements.txt
python embedder.py

# Start dashboard
cd dashboard
npm install && npm run dev

# Add tasks
cargo run -- tasks add "fix failing tests"
cargo run -- tasks add "add pagination to the API"

# Launch swarm (3 parallel agents)
cargo run -- swarm \
  --repo https://github.com/markkovari/ngrx-todo \
  --agents 3 \
  --nats-url nats://localhost:4222
```

## Deploy on OrbStack K8s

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

## Definition of done

- [x] 3+ agents running in parallel without port or git collisions
- [x] Agents don't duplicate work already in knowledge layer
- [x] Dashboard shows live conversation logs per agent over WebSocket
- [x] PRs created automatically after agent completes work
- [x] Operator can add new tasks from dashboard
- [x] Embedder stores conversation vectors for cross-agent knowledge sharing
- [x] System deployable on OrbStack K8s via single Helm command
