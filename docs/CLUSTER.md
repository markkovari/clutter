# Cluster Setup & Node Management

## Overview

Clutter runs agents in containers (Docker or Kubernetes). Each agent gets its own isolated environment with Claude Code, SSH keys, and GitHub CLI auth — all propagated from the host that runs the control-plane.

## Backends

### Docker (default)

Agents run as Docker containers on the same host as the control-plane. No cluster setup needed.

```bash
./clutter-control-plane serve --port 3001 --agents 2 --backend docker --image clutter-agent:latest
```

**Credential flow:**
1. Control-plane reads `~/.claude/` and `~/.claude.json` from the host
2. Claude OAuth token is extracted from macOS Keychain (`Claude Code-credentials`)
3. SSH config is rewritten to strip macOS-only directives (`UseKeychain`, `AddKeysToAgent`)
4. `GH_TOKEN` is extracted via `gh auth token`
5. All credentials are bind-mounted into the container

### Kubernetes

Agents run as K8s Jobs with per-agent namespace isolation.

```bash
./clutter-control-plane serve --port 3001 --agents 4 --backend k8s --image clutter-agent:latest
```

**Requirements:**
- A running K8s cluster accessible via `~/.kube/config`
- `metrics-server` installed (for dashboard resource monitoring)
- The `clutter-agent:latest` image available to the cluster (local registry or pre-pulled)

## Adding Nodes to K8s

### OrbStack (local dev)

OrbStack provides a single-node K8s cluster out of the box. No extra nodes needed for local development.

### Cloud (production)

For multi-node clusters, add worker nodes through your cloud provider:

```bash
# Example: add a node pool to an existing GKE cluster
gcloud container node-pools create agent-pool \
  --cluster=clutter \
  --num-nodes=3 \
  --machine-type=e2-standard-4 \
  --spot

# Example: add nodes to an EKS cluster
eksctl create nodegroup \
  --cluster=clutter \
  --name=agent-nodes \
  --node-type=m5.xlarge \
  --nodes=3 \
  --nodes-min=1 \
  --nodes-max=10
```

### Bare metal / on-premise

Join nodes to the cluster using `kubeadm`:

```bash
# On the control-plane node, generate a join token:
kubeadm token create --print-join-command

# On the new worker node, run the output:
kubeadm join <control-plane-ip>:6443 --token <token> --discovery-token-ca-cert-hash sha256:<hash>
```

### Metrics server

Install metrics-server so the dashboard shows node/pod resource usage:

```bash
kubectl apply -f https://github.com/kubernetes-sigs/metrics-server/releases/latest/download/components.yaml

# For local clusters (OrbStack, minikube, kind), add --kubelet-insecure-tls:
kubectl patch deployment metrics-server -n kube-system \
  --type='json' \
  -p='[{"op":"add","path":"/spec/template/spec/containers/0/args/-","value":"--kubelet-insecure-tls"}]'
```

## Credential Propagation

### How credentials flow to agent containers

```mermaid
flowchart LR
    subgraph Host["Host machine"]
        HC["~/.claude/"]
        HCJ["~/.claude.json"]
        MK["macOS Keychain"]
        HS["~/.ssh/"]
        HSC["~/.ssh/config"]
        HK["~/.kube/config"]
        HGH["~/.config/gh/"]
        GAT["gh auth token"]
        AAK["$ANTHROPIC_API_KEY"]
    end

    subgraph Agent["Agent container"]
        AC["/home/agent/.claude/"]
        ACJ["/home/agent/.claude.json"]
        ACR["/home/agent/.claude/.credentials.json"]
        ASH["/home/agent/.ssh-host/ (read-only)"]
        ASC["/home/agent/.ssh/config"]
        AKC["/home/agent/.kube/config (read-only)"]
        AGH["/home/agent/.config/gh/ (read-only)"]
        EGH["GH_TOKEN"]
        EAK["ANTHROPIC_API_KEY"]
    end

    HC -->|bind-mount| AC
    HCJ -->|bind-mount| ACJ
    MK -->|extract| ACR
    HS -->|bind-mount| ASH
    HSC -->|rewrite| ASC
    HK -->|bind-mount| AKC
    HGH -->|bind-mount| AGH
    GAT -->|env var| EGH
    AAK -->|env var| EAK
```

### Docker backend specifics

- Credentials are bind-mounted directly from the host filesystem
- The control-plane process must have access to all credential paths
- Docker socket (`/var/run/docker.sock`) is mounted so agents can build images

### K8s backend specifics (multi-node ready)

Credentials are packaged into K8s Secrets on each job creation — no `hostPath` mounts. This means agents can be scheduled on **any node** in the cluster.

```mermaid
flowchart TD
    subgraph Host["Host machine (control-plane)"]
        SSH["~/.ssh/*"]
        SSHC["~/.ssh/config"]
        MK["macOS Keychain"]
        CJ["~/.claude.json"]
        KC["~/.kube/config"]
    end

    SSH -->|read once| S1["K8s Secret creds-ssh-{job}"]
    SSHC -->|rewrite| S1
    MK -->|extract| S2["K8s Secret creds-claude-{job}"]
    CJ -->|read| S2
    KC -->|read| S3["K8s Secret kube-config"]

    S1 --> INIT["init container"]
    S2 --> INIT
    S3 --> INIT

    INIT -->|copies to writable emptyDir| POD["Agent pod<br/>/home/agent/.ssh<br/>/home/agent/.claude"]
```

- Init container (`busybox`) copies Secret contents into writable emptyDir volumes
- SSH keys get `chmod 600` via init container
- Claude gets writable `.claude/` (needed for backups/session state)
- Secrets are labeled `clutter/job-name` and cleaned up when the Job is deleted
- `ANTHROPIC_API_KEY`, `GH_TOKEN` passed as env vars (extracted at job creation time)
- Per-agent namespaces have NetworkPolicies:
  - **Ingress**: only intra-namespace
  - **Egress**: kube-dns + clutter-system namespace + internet (HTTPS), private IPs blocked

### What agents need

| Credential | Purpose | Required? |
|------------|---------|-----------|
| Claude OAuth / API key | Running Claude Code | Yes |
| SSH key | Git clone/push via SSH | Yes (for private repos) |
| GH_TOKEN | Creating PRs via `gh` CLI | Recommended |
| kubeconfig | Agent kubectl/helm access | Optional |

### Refreshing credentials

- **Claude OAuth**: Tokens auto-refresh. If the token expires, re-authenticate on the host with `claude` and restart the control-plane.
- **SSH keys**: Static files. Rotate by replacing the key on the host and restarting.
- **GH_TOKEN**: Extracted fresh on each container start via `gh auth token`.
- **ANTHROPIC_API_KEY**: Set as an env var on the control-plane process. Update by restarting with the new key.

## Agent Scheduling

The dashboard shows **schedulable agent slots** calculated as:

```
slots = min(total_cpu / 500m, total_memory / 512Mi) - running_agents
```

Default agent resource requirements:
- **CPU**: 500 millicores (0.5 core)
- **Memory**: 512 MB

These are conservative defaults. Actual Claude Code usage is bursty — mostly idle during API calls, CPU-intensive during tool execution.

## Multi-Instance Deployment

Run the control-plane on multiple machines. Each instance manages its own agents while sharing the task queue via SurrealDB and events via NATS.

```bash
# Machine A (picur)
./clutter-control-plane serve \
  --instance-id picur \
  --surreal-url ws://shared-surreal:8000 \
  --nats-url nats://shared-nats:4222 \
  --min-agents 1 --max-agents 3

# Machine B (bobocat)
./clutter-control-plane serve \
  --instance-id bobocat \
  --surreal-url ws://shared-surreal:8000 \
  --nats-url nats://shared-nats:4222 \
  --min-agents 0 --max-agents 5
```

How it works:
- **Task claiming is atomic** — SurrealDB `WHERE status = 'open'` prevents double-claiming across instances
- **Each instance scales independently** — picur has max 3, bobocat has max 5 = 8 total agents
- **Agent IDs include instance ID** — `picur-agent-1`, `bobocat-agent-2` for traceability
- **Orphan cleanup on restart** — each instance cleans up its own stale containers on startup
- **Events flow through NATS** — all instances see all agent events, dashboards on any instance show everything

## Task Fuel System

Each task has a wall-clock time limit to prevent runaway agents:

```bash
./clutter-control-plane serve --task-fuel-mins 15  # kill agents after 15 min (default)
./clutter-control-plane serve --task-fuel-mins 0   # unlimited (not recommended)
```

When fuel runs out, the container is killed and the task is requeued for retry (if attempts remain).

## Monitoring

The dashboard `/api/cluster` endpoint returns:
- Node count, status, CPU/memory capacity and allocatable
- Running agent jobs with status and task assignment
- Calculated schedulable slots

When `--backend k8s`, the resource monitor queries the K8s metrics API (`metrics.k8s.io/v1beta1`) for real-time CPU/memory from nodes and agent pods.
