# Glossary

Terms used throughout this project's documentation. Definitions are authoritative — if a phase doc conflicts with this glossary, update the phase doc.

## Core Concepts

**Agent**
A Docker container running a Claude AI session with its own isolated workspace. Each agent operates independently: it clones the target monorepo, executes pipeline steps, and reports results. Agents never communicate directly with each other — all coordination flows through the control plane, NATS, and SurrealDB.

**Control Plane**
The central Rust binary that orchestrates the system. Responsibilities grow per phase:
- Phase 1: Spin up one agent container, poll its state file
- Phase 2: Subscribe to NATS events, store in SurrealDB, expose CLI queries
- Phase 3: Manage task queue, coordinate multiple agents, create PRs, run dashboard
- Phase 4: Resource-aware scheduling, scaling

**Workspace**
The filesystem root inside an agent container, mounted at `/workspace`. Contains the cloned monorepo, build artifacts, and the agent's state file. Each agent has its own workspace — no shared volumes between agents.

**Task**
A unit of work described in SurrealDB (Phase 3+). Tasks have a lifecycle: `open → claimed → in_progress → done | failed`. Agents claim tasks atomically from the task queue. In Phase 1–2, there is no formal task concept — the agent simply executes its pipeline.

**Pipeline**
The ordered sequence of install, build, run, and test steps defined in `orchestration.toml`. The agent executes these sequentially, updating its state after each step. A pipeline failure at any step halts execution and marks the agent as failed.

## Communication & Storage

**State File**
`/workspace/state.json` — the agent's status report in Phase 1. The control plane polls this file to determine agent progress. Replaced by NATS events in Phase 2+, but retained for human-blocking interactions (e.g., approval requests).

**Event**
A structured JSON message published to NATS representing a pipeline stage transition. Contains `agent_id`, `task_id`, `stage`, `status`, `error`, and `timestamp`. Events are the primary observation mechanism from Phase 2 onward.

**Event Bus (NATS)**
The messaging system connecting agents to the control plane. Agents publish events; the control plane subscribes and stores them. NATS is observation-only in Phase 2 — it becomes coordination-capable in Phase 3 (task claiming, conflict detection).

**SurrealDB**
The single database serving both structured storage (events, tasks, agent metadata) and vector search (knowledge layer). Chosen specifically because it combines relational queries with native vector embedding support, avoiding a separate vector database.

## Multi-Agent Concepts (Phase 3+)

**Knowledge Layer**
Vector embeddings of agent conversation chunks and task results stored in SurrealDB. Before starting work, agents query the knowledge layer semantically: "has anyone hit this error before?" or "what was tried for feature X?" This prevents duplicate work and surfaces prior context.

**Work Stealing**
The pattern by which agents claim tasks. Agents subscribe to the task queue via SurrealDB LIVE queries. When a new task appears, an agent claims it with an atomic UPDATE transaction. The first agent to claim wins; others move on to the next available task.

**Embedder**
A separate Docker container that converts text (conversation chunks, task results, error logs) into vector embeddings. Agents push raw text to a NATS subject; the embedder batches and writes vectors to SurrealDB. Runs as a single instance initially, with horizontal scaling in Phase 4.

**Conflict Detection**
The control plane tracks which files/modules each active agent is modifying. If two agents touch overlapping paths, the control plane warns the operator. This is advisory, not blocking — the operator decides how to resolve.

## Configuration

**orchestration.toml**
The configuration file at the monorepo root that defines the pipeline. Specifies services (backend, frontend, etc.) with their install/build/run commands, and test runners (e2e, unit, integration). See [ORCHESTRATION_SPEC.md](./ORCHESTRATION_SPEC.md) for the full schema.

## Infrastructure

**Port Isolation**
Each agent container runs in its own Docker network namespace. Services inside the container use their default ports (e.g., 3000, 5432) without conflict because they're isolated from other agents and the host.

**Build Cache**
Shared cargo/npm/dotnet cache volumes mounted across agent containers (Phase 2+). Reduces cold start time by reusing previously compiled dependencies. Cache hit rates are monitored to measure effectiveness.
