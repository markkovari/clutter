# Architecture

This document describes the system's components, their interactions, data flows, and isolation model in detail. For term definitions, see [GLOSSARY.md](./GLOSSARY.md). For the rationale behind technology choices, see the [ADRs](./adr/).

## Component Diagram

```
┌─────────────────────────────────────────────────────────┐
│                    Host Machine / VM                     │
│                                                         │
│  ┌───────────────────────────────────────────────────┐  │
│  │              Control Plane (Rust)                  │  │
│  │                                                   │  │
│  │  ┌──────────┐  ┌──────────┐  ┌───────────────┐   │  │
│  │  │ Agent    │  │ State    │  │ CLI / Dashboard│   │  │
│  │  │ Manager  │  │ Poller   │  │ Server         │   │  │
│  │  └────┬─────┘  └────┬─────┘  └───────────────┘   │  │
│  └───────┼──────────────┼────────────────────────────┘  │
│          │              │                                │
│          │ Docker API   │ read state.json (P1)           │
│          │              │ NATS subscribe (P2+)           │
│          ▼              ▼                                │
│  ┌──────────────┐  ┌──────────────┐  ┌──────────────┐  │
│  │  Agent 1     │  │  Agent 2     │  │  Agent N     │  │
│  │  (Docker)    │  │  (Docker)    │  │  (Docker)    │  │
│  │              │  │              │  │              │  │
│  │  /workspace  │  │  /workspace  │  │  /workspace  │  │
│  │  ├── repo/   │  │  ├── repo/   │  │  ├── repo/   │  │
│  │  └── state   │  │  └── state   │  │  └── state   │  │
│  │      .json   │  │      .json   │  │      .json   │  │
│  └──────────────┘  └──────────────┘  └──────────────┘  │
│          │                                    │         │
│          └──────────┐    ┌────────────────────┘         │
│                     ▼    ▼                              │
│              ┌──────────────┐    ┌──────────────┐       │
│              │   NATS       │    │  SurrealDB   │       │
│              │   (P2+)      │◄──►│  (P2+)       │       │
│              └──────────────┘    └──────────────┘       │
│                                         │               │
│                                  ┌──────┴──────┐        │
│                                  │  Embedder   │        │
│                                  │  (P3+)      │        │
│                                  └─────────────┘        │
└─────────────────────────────────────────────────────────┘

P1 = Phase 1 only    P2+ = Phase 2 onward    P3+ = Phase 3 onward
```

## Agent State Machine

An agent transitions through these states during its lifecycle:

```
                    ┌─────────────────────┐
                    │                     │
                    ▼                     │
┌─────────┐   ┌─────────┐   ┌─────────┐ │
│ starting │──►│ cloning │──►│ running │─┘  (retry on transient failure)
└─────────┘   └────┬────┘   └────┬────┘
                   │              │
                   │              ├──────────────────┐
                   │              │                  │
                   │              ▼                  ▼
                   │    ┌──────────────────┐   ┌─────────┐
                   │    │ waiting_for_input │   │  done   │
                   │    └────────┬─────────┘   └─────────┘
                   │             │
                   │             │ (operator unblocks)
                   │             ▼
                   │         ┌─────────┐
                   └────────►│ failed  │
                             └─────────┘
```

| State | Description |
|-------|-------------|
| `starting` | Container created, image pulled, environment initialized |
| `cloning` | Cloning the target monorepo into `/workspace` |
| `running` | Executing pipeline steps from `orchestration.toml` |
| `waiting_for_input` | Blocked on human approval (e.g., migration confirmation) |
| `done` | All pipeline steps completed successfully |
| `failed` | A step failed irrecoverably, or clone failed |

## Container Lifecycle

```
Control Plane                          Docker Daemon
     │                                      │
     │── docker create (image, env, net) ──►│
     │◄── container ID ────────────────────│
     │                                      │
     │── docker start ─────────────────────►│
     │                                      │
     │   ┌──── poll loop ────┐              │
     │   │ read state.json   │              │  Agent runs pipeline
     │   │ (or NATS in P2+)  │              │  inside container
     │   └───────────────────┘              │
     │                                      │
     │◄── state: done/failed ──────────────│
     │                                      │
     │── docker stop ──────────────────────►│
     │── docker rm ────────────────────────►│
     │                                      │
```

## Data Flow by Phase

### Phase 1: File-Based State

```
orchestration.toml ──► Agent reads config
                            │
                            ▼
                    Execute pipeline steps
                            │
                            ▼
                    Write /workspace/state.json
                            │
                            ▼
                    Control Plane polls state.json
                            │
                            ▼
                    Display status in terminal
```

### Phase 2: Event Streaming

```
Agent executes step ──► Publish event to NATS
                              │
                              ▼
                    Control Plane subscribes
                              │
                              ▼
                    Store event in SurrealDB
                              │
                              ▼
                    CLI queries SurrealDB
```

### Phase 3: Multi-Agent Coordination

```
Operator creates task ──► SurrealDB task queue
                                │
                    LIVE query fires to agents
                                │
                    Agent claims task (atomic)
                                │
                    Agent queries knowledge layer
                                │
                    Agent executes pipeline
                                │
                    Agent commits to branch, pushes
                                │
                    Control Plane creates PR
                                │
                    Embedder stores conversation vectors
```

## Network Isolation Model

Each agent container runs in its own Docker network namespace:

```
┌─────────────────────────┐
│  Agent 1 Network        │
│  ┌────────┐ ┌────────┐  │
│  │ :3000  │ │ :5432  │  │  (frontend, database)
│  │frontend│ │postgres│  │
│  └────────┘ └────────┘  │
└─────────────────────────┘

┌─────────────────────────┐
│  Agent 2 Network        │
│  ┌────────┐ ┌────────┐  │
│  │ :3000  │ │ :5432  │  │  (same ports, no conflict)
│  │frontend│ │postgres│  │
│  └────────┘ └────────┘  │
└─────────────────────────┘

┌─────────────────────────┐
│  Shared Network         │
│  ┌──────┐  ┌──────────┐ │
│  │ NATS │  │ SurrealDB│ │  (control plane services)
│  │:4222 │  │ :8000    │ │
│  └──────┘  └──────────┘ │
└─────────────────────────┘
```

Agents connect to the shared network only for NATS/SurrealDB access (Phase 2+). In Phase 1, agents have no external network access — only the control plane reads their state file via Docker volume or `docker cp`.

## Filesystem Layout Inside Agent Container

```
/workspace/
├── state.json                  # Agent status report
├── orchestration.toml          # Pipeline config (from repo root)
├── <monorepo contents>/
│   ├── backend/
│   ├── frontend/
│   ├── tests/
│   └── ...
└── .cache/                     # Shared build cache mount point
    ├── cargo/
    ├── npm/
    └── nuget/
```

## Scaling Path

```
Phase 1          Phase 2-3              Phase 4
─────────        ──────────             ──────────
Single agent     Docker Compose         Kubernetes (k3s)
Local only       Single host            Multi-node bare metal
File state       NATS + SurrealDB       HPA on embedder
Manual poll      Event-driven           Resource-aware scheduling
                                        Tailscale mesh between nodes
```
