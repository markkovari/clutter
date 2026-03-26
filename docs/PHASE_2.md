# Phase 2 — Persistence & Event Log

**Goal**: Replace the file-based state with NATS event streaming. Every pipeline stage publishes an event. Control plane subscribes and aggregates. History is queryable.

**Estimated effort**: 30–40h with AI assistance

## What this phase delivers

- NATS running locally (Docker Compose)
- Agent publishes structured events to NATS for every pipeline stage
- Control plane subscribes and stores events to local SurrealDB instance
- Basic CLI query: `show all failed steps from today`, `show agent status`
- Shared cargo/build cache mounted across containers (first optimization)

## Non-goals

- No dashboard UI yet
- No multiple agents
- No git commits or PRs

## Event schema
```json
{
  "agent_id": "agent-1",
  "task_id": "task-abc123",
  "stage": "backend.build | frontend.install | e2e.test | docker.build | ...",
  "status": "started | success | failed | waiting",
  "error": "optional error output",
  "timestamp": "2026-03-25T10:00:00Z"
}
```

## SurrealDB schema (initial)
```sql
DEFINE TABLE events SCHEMAFULL;
DEFINE FIELD agent_id ON events TYPE string;
DEFINE FIELD task_id ON events TYPE string;
DEFINE FIELD stage ON events TYPE string;
DEFINE FIELD status ON events TYPE string;
DEFINE FIELD error ON events TYPE option<string>;
DEFINE FIELD timestamp ON events TYPE datetime;
```

## Useful queries
```sql
-- All failures today
SELECT * FROM events WHERE status = 'failed' AND timestamp > time::now() - 1d;

-- Current state of agent-1
SELECT * FROM events WHERE agent_id = 'agent-1' ORDER BY timestamp DESC LIMIT 10;
```

## Human interaction

Same as phase 1 — state file for blocking interactions. NATS is observation only at this stage.

## Definition of done

- NATS + SurrealDB running locally
- All pipeline stages emit events
- Control plane stores events in SurrealDB
- Operator can query history via CLI or SurrealDB console