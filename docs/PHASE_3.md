# Phase 3 — Multi-Agent Coordination

**Goal**: Run multiple agents in parallel without collisions. Agents share a knowledge layer, claim tasks from a queue, coordinate via NATS, and surface status to a dashboard.

**Estimated effort**: 80–120h with AI assistance

## What this phase delivers

- Task queue in SurrealDB — agents subscribe via LIVE queries (SurrealDB watch)
- Work stealing: agents claim unclaimed tasks, publish claim event to NATS
- Isolated Docker workspaces per agent (own cloned monorepo, own network namespace)
- Pre-work context check: agents query SurrealDB vector knowledge before starting
- Agents commit changes to feature branches, push, control plane creates PRs automatically
- Basic dashboard (React) showing all agent states, task queue, failures, PRs created
- Notifications (Slack/email) when agents block or need approval
- Timeout + failure reporting for deadlocked agents

## Task schema
```sql
DEFINE TABLE tasks SCHEMAFULL;
DEFINE FIELD description ON tasks TYPE string;
DEFINE FIELD status ON tasks TYPE string; -- open | claimed | in_progress | done | failed
DEFINE FIELD claimed_by ON tasks TYPE option<string>;
DEFINE FIELD result ON tasks TYPE option<string>;
DEFINE FIELD created_at ON tasks TYPE datetime;
DEFINE FIELD updated_at ON tasks TYPE datetime;
```

## Agent lifecycle per task

1. LIVE query fires — new task available
2. Agent queries knowledge layer: "what's been tried for this?"
3. Agent claims task (UPDATE tasks SET status='claimed', claimed_by='agent-2')
4. Agent publishes `task.claimed` event to NATS
5. Agent runs full pipeline
6. Agent commits to branch, pushes
7. Control plane detects push, creates PR
8. Agent publishes `task.done` or `task.failed`
9. Conversation + results chunked and embedded into SurrealDB knowledge layer (background job)

## Knowledge layer

Conversation chunks and task results stored as vector embeddings in SurrealDB. Agents query semantically before starting work: "has anyone implemented feature X or hit this error before?"

Embedder service runs as a separate container, agents push chunks to a NATS subject, embedder batches and writes to SurrealDB.

## Conflict avoidance

- Task claiming is atomic (SurrealDB transaction)
- Agents publish what files/modules they're touching
- Control plane detects overlapping file paths across active agents and warns

## Dashboard

- Live view of all agents and their current step
- Task queue: open, in progress, done, failed
- PRs created by agents with status
- Approval queue for blocked agents
- Start new task button
- Kill/restart agent button

## Notifications

Control plane publishes to notification service when:
- Agent blocks (waiting_for_input)
- Task fails
- PR is created and ready for review

## Definition of done

- 3+ agents running in parallel without port or git collisions
- Agents don't duplicate work already in knowledge layer
- Dashboard shows live status of all agents
- PRs created automatically after agent completes work
- Operator can start new tasks and approve blocked agents from dashboard