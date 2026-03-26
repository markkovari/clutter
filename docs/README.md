# Parallel Agent Orchestration System

A multi-phase system for running multiple AI agents in isolated environments, coordinated via NATS and SurrealDB, with a unified dashboard for oversight.

## Vision

Run multiple Claude sessions in parallel — each with its own isolated environment (database, frontend, backend, playwright tests) — coordinated by a central control plane. Agents share knowledge, avoid duplicate work, and surface blockers to a human operator via a dashboard and notifications.

## Architecture Overview
```
Control Plane (Rust binary on cloud VM)
├── Task Queue (SurrealDB)
├── Event Bus (NATS)
├── Knowledge Layer (SurrealDB with vector search)
├── Dashboard (TypeScript/React)
└── Agent Manager
    ├── Agent 1 (Docker container, isolated workspace)
    ├── Agent 2 (Docker container, isolated workspace)
    └── Agent N (Docker container, isolated workspace)
```

## Tech Stack

| Component | Technology |
|-----------|-----------|
| Control plane | Rust (single binary) |
| Dashboard | TypeScript / React |
| Event bus | NATS |
| Storage | SurrealDB (structured + vector) |
| Orchestration | Docker Compose → Kubernetes |
| Repos | Monorepo per project |

## Phases

- [Phase 1 — Single Agent, Local](./PHASE_1.md)
- [Phase 2 — Persistence & Event Log](./PHASE_2.md)
- [Phase 3 — Multi-Agent Coordination](./PHASE_3.md)
- [Phase 4 — Optimization & Scale](./PHASE_4.md)

## Effort Estimates (with AI assistance)

| Phase | Hours |
|-------|-------|
| Phase 1 | 40–60h |
| Phase 2 | 30–40h |
| Phase 3 | 80–120h |
| Phase 4 | TBD |

## Documentation

- [Architecture](./ARCHITECTURE.md) — Component diagrams, state machines, data flows
- [Glossary](./GLOSSARY.md) — Authoritative term definitions
- [Orchestration Spec](./ORCHESTRATION_SPEC.md) — `orchestration.toml` schema and examples
- [Contributing](./CONTRIBUTING.md) — Branch naming, commit style, PR flow
- Architecture Decision Records:
  - [ADR-001: Rust Control Plane](./adr/001-rust-control-plane.md)
  - [ADR-002: SurrealDB over PostgreSQL](./adr/002-surrealdb-over-postgres.md)
  - [ADR-003: NATS Event Bus](./adr/003-nats-event-bus.md)
  - [ADR-004: Docker Isolation](./adr/004-docker-isolation.md)
  - [ADR-005: Monorepo Pattern](./adr/005-monorepo-pattern.md)
  - [ADR-006: File State before Events](./adr/006-file-state-before-events.md)

## Key Design Decisions

- **Pluggable backends**: Docker Compose for local/single-node, Kubernetes for multi-node bare metal
- **No direct agent-to-agent talk**: Coordination via SurrealDB state + NATS events only
- **Work stealing**: Agents subscribe to task queue via SurrealDB LIVE queries, claim work, publish progress
- **Isolated workspaces**: Each agent container clones its own monorepo — no shared volumes, no git collisions
- **Port isolation**: Docker network namespace per agent; playwright runs inside the container
- **Centralized embedder**: Agents queue conversation chunks, one embedder batches and stores in SurrealDB vector
- **Long-running sessions**: All processes persist on homelab/VM independent of laptop connection
- **Monorepo**: Single repo per project avoids drift; agents commit to branches, control plane creates PRs