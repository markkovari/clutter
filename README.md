# Clutter

Multi-agent orchestration system that parallelizes code changes across monorepos using AI agents. Each agent runs in an isolated container with its own workspace, executes a defined pipeline of build/test steps, and reports results back through an event-driven architecture.

## Architecture

```mermaid
graph TD
    subgraph CP["Control Plane (Rust/Axum)"]
        SW[Swarm Worker]
        NS[NATS Sub]
        DA[Dashboard API<br/>HTTP + WebSocket]
    end

    SW -->|K8s / Docker| AP[Agent Pods<br/>isolated]
    NS --- NATS[NATS JetStream]
    DA -->|WebSocket| DASH[Dashboard<br/>React + Vite]

    NATS --- SDB[SurrealDB]
    NATS --- EMB[Embedder<br/>Rust]
    NATS --- KN[Knowledge<br/>vectors]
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

Tasks are the unit of work in Clutter. Each task moves through a deterministic state machine, with automatic retries and timeout recovery built in.

### State Machine

```mermaid
stateDiagram-v2
    [*] --> open : POST /api/tasks
    open --> claimed : agent claims (atomic tx)
    claimed --> in_progress : agent starts execution
    in_progress --> done : success
    in_progress --> open : failure + retries remaining
    in_progress --> failed : failure + max attempts reached
    claimed --> open : timeout (watchdog)
    in_progress --> open : timeout (watchdog)
```

| State | Meaning |
|-------|---------|
| `open` | Queued, waiting for an agent to claim it |
| `claimed` | An agent has reserved this task (atomic -- first claim wins) |
| `in_progress` | Agent is actively executing in its container |
| `done` | Completed successfully; result, branch, and PR URL recorded |
| `failed` | All retry attempts exhausted |

### Data Flow

```mermaid
flowchart LR
    A[POST /api/tasks] --> B[SurrealDB]
    B --> C[Swarm worker claims<br/>atomic tx]
    C --> D[Provision agent namespace]
    D --> E[Agent runs pipeline]
    E --> F[NATS events]
    F --> G[SurrealDB + WebSocket]
    G --> H[Dashboard]
```

### Examples

#### 1. Create a task (API)

```bash
curl -X POST http://localhost:3001/api/tasks \
  -H "Content-Type: application/json" \
  -d '{
    "description": "Add input validation to the signup form",
    "repo_url": "https://github.com/acme/webapp",
    "max_attempts": 3
  }'
```

Response:

```json
{
  "id": "tasks:a1b2c3d4",
  "description": "Add input validation to the signup form",
  "status": "open",
  "attempts": 0,
  "max_attempts": 3,
  "created_at": "2026-03-30T10:00:00Z"
}
```

#### 2. Create a task (CLI)

```bash
cargo run -- tasks add "Add input validation to the signup form"
```

#### 3. Start a swarm to process tasks

```bash
cargo run -- swarm \
  --repo https://github.com/acme/webapp \
  --agents 3 \
  --task-timeout-mins 60 \
  --nats-url nats://localhost:4222
```

The swarm spawns up to 3 agents. Each agent loops:

1. **Claim** -- atomically claims the oldest `open` task via a SurrealDB `UPDATE ... WHERE status = 'open'` guard. First writer wins; others retry.
2. **Provision** -- creates an isolated namespace (K8s) or container (Docker) with a fresh repo clone.
3. **Execute** -- runs the AI agent pipeline. Heartbeats (`POST /api/tasks/{id}/heartbeat`) keep the task alive.
4. **Complete or retry** -- on success the task moves to `done` with its branch name and PR URL. On failure, if `attempts < max_attempts`, it's requeued to `open` for another agent to pick up.

#### 4. Monitor via the dashboard API

List all tasks:

```bash
curl http://localhost:3001/api/tasks
```

Filter by status:

```bash
curl http://localhost:3001/api/tasks?status=in_progress
```

Get a single task:

```bash
curl http://localhost:3001/api/tasks/a1b2c3d4
```

#### 5. Successful completion

When an agent finishes, the task is patched with results:

```bash
curl -X PATCH http://localhost:3001/api/tasks/a1b2c3d4 \
  -H "Content-Type: application/json" \
  -d '{
    "status": "done",
    "result": "Added Zod validation to all form fields",
    "branch_name": "agent-1/add-input-validation",
    "pr_url": "https://github.com/acme/webapp/pull/42"
  }'
```

The control plane also stores a knowledge entry (`task_summary` tagged `success`) so future agents can learn from prior work.

#### 6. Failure and automatic retry

If an agent fails on attempt 1 of 3:

```
in_progress → open   (attempts: 1, requeued for next agent)
```

A NATS `tasks.available` event notifies idle workers. Another agent claims the task and tries again. After 3 failures:

```
in_progress → failed  (reason recorded, knowledge entry tagged "failure")
```

#### 7. Manual requeue

Force a failed or stuck task back to `open`:

```bash
curl -X POST http://localhost:3001/api/tasks/a1b2c3d4/requeue
```

#### 8. Timeout recovery

A background watchdog (configurable via `--task-timeout-mins`, default 60) scans for tasks stuck in `claimed` or `in_progress` longer than the threshold. Stale tasks are automatically requeued to `open` and workers are notified via NATS.

### Task Fields

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `id` | string | auto (UUID) | Unique identifier |
| `description` | string | required | What the agent should do (max 500 chars) |
| `repo_url` | string? | null | Override repo URL (falls back to project default) |
| `project_id` | string? | null | Associated project |
| `status` | enum | `open` | `open` / `claimed` / `in_progress` / `done` / `failed` |
| `claimed_by` | string? | null | Agent ID that claimed the task |
| `result` | string? | null | Completion message or failure reason |
| `branch_name` | string? | null | Git branch the agent created |
| `pr_url` | string? | null | Pull request URL |
| `attempts` | int | 0 | Number of execution attempts so far |
| `max_attempts` | int | 3 | Maximum retries before permanent failure |
| `max_turns` | int | 0 | AI conversation turn limit (0 = global default of 30) |
| `duration_secs` | int | 0 | Wall-clock execution time |
| `created_at` | datetime | now | Creation timestamp |
| `updated_at` | datetime | now | Last modification (also used for timeout detection) |

### API Reference

| Method | Endpoint | Description |
|--------|----------|-------------|
| `GET` | `/api/tasks` | List all tasks (optional `?status=` filter) |
| `POST` | `/api/tasks` | Create a new task |
| `GET` | `/api/tasks/{id}` | Get a single task |
| `PATCH` | `/api/tasks/{id}` | Mark done + set result/branch/PR |
| `PUT` | `/api/tasks/{id}` | Update description or repo_url |
| `DELETE` | `/api/tasks/{id}` | Delete a task |
| `POST` | `/api/tasks/{id}/requeue` | Reset task to `open` |
| `POST` | `/api/tasks/{id}/heartbeat` | Extend timeout (returns 204) |
| `GET` | `/api/tasks/{id}/events` | List pipeline events for a task |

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
