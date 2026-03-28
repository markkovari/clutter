# Architecture

This document describes the system's components, interactions, data flows, and isolation model. For term definitions, see [GLOSSARY.md](./GLOSSARY.md). For rationale behind technology choices, see the [ADRs](./adr/).

## Component Diagram

```mermaid
graph TD
    subgraph KNS["clutter-system namespace (K8s)"]
        subgraph CP["Control Plane (Rust / Axum)"]
            SW[Swarm Worker]
            NS[NATS Sub]
            DAPI["Dashboard API<br/>HTTP + WebSocket /ws"]
        end

        SW -->|K8s API| K8S["K8s Module<br/>(kube-rs)"]
        NS ---|broadcast chan| DAPI
        DAPI -->|WebSocket| DASH["Dashboard<br/>(nginx + Vite)"]

        K8S -->|creates ns| NATS["NATS<br/>(JetStream)"]
        K8S --> SDB["SurrealDB<br/>(RocksDB / memory)"]
        K8S --> EMB["Embedder<br/>(Python)"]
        NS --> NATS
        NS --> SDB
    end

    K8S -->|provisions| A1NS
    K8S -->|provisions| A2NS

    subgraph A1NS["clutter-agent-1"]
        A1["Agent Pod<br/>bash loop, claude CLI<br/>helm / kubectl"]
        A1NP["NetworkPolicy: deny-all except<br/>kube-dns + HTTPS + clutter-system"]
    end

    subgraph A2NS["clutter-agent-2"]
        A2["Agent Pod<br/>bash loop, claude CLI<br/>helm / kubectl"]
        A2NP["NetworkPolicy: deny-all except<br/>kube-dns + HTTPS + clutter-system"]
    end
```

## Agent State Machine

```mermaid
stateDiagram-v2
    [*] --> starting
    starting --> cloning
    cloning --> running
    running --> done
    running --> claude_fix: test failure
    claude_fix: claude fix iteration
    claude_fix --> running: rebuild + redeploy
    running --> running: retry on transient failure
    claude_fix --> failed: MAX_RETRIES exhausted
    done --> [*]
    failed --> [*]
```

## Data Flow

### Agent conversation → dashboard

```mermaid
flowchart LR
    Agent["Agent (bash)"] --> POST["POST /api/conversation"]
    POST --> BC[Broadcaster]
    BC --> WS["/ws WebSocket"]
    WS --> Browser

    Agent --> NATS["NATS agent.{id}.conversation"]
    NATS --> Embedder
    Embedder --> chunk["chunk text"]
    Embedder --> embed["embed (Ollama / OpenAI)"]
    Embedder --> SDB["SurrealDB knowledge table"]
```

### Pipeline events → dashboard

```mermaid
flowchart LR
    Agent["Agent (bash)"] --> NATS["NATS agent.{id}.pipeline"]
    NATS --> CPNS["Control Plane NATS subscriber"]
    CPNS --> SDB["SurrealDB events table"]
    CPNS --> BC[Broadcaster]
    BC --> WS["/ws WebSocket"]
    WS --> Browser
```

### Task lifecycle

```mermaid
flowchart TD
    Op["Operator / Dashboard"] --> POST["POST /api/tasks"]
    POST --> SDB["SurrealDB tasks table"]
    SDB --> Swarm["Swarm worker polls, claims (atomic tx)"]
    Swarm --> K8S["K8s: provision namespace + deploy agent pod"]
    K8S --> Agent["Agent runs feedback loop"]
    Agent --> PATCH["PATCH /api/tasks/:id (PR URL)"]
    PATCH --> Update["SurrealDB update"]
    PATCH --> WS["WsEvent::TaskUpdate"]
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

| | Phase 1 | Phase 2-3 | Phase 4 (planned) |
|---|---|---|---|
| **Agents** | Single agent | OrbStack K8s | k3s multi-node |
| **Hosts** | Local only | Single host | Multiple bare-metal nodes |
| **State** | File state | NATS + SurrealDB | HPA (KEDA) on embedder |
| **Updates** | Manual poll | Event-driven WS | Resource-aware + queue depth metrics |
| **Cache** | No cache | Named volumes | Shared PVC cache |
| **Isolation** | Plain Docker | Airgapped K8s ns | Vault / ESO for secrets |
