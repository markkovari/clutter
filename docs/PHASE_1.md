# Phase 1 — Single Agent, Local

**Goal**: Get one agent running locally with Docker, executing code changes and tests in an isolated container. Prove the loop works. Nothing fancy.

**Estimated effort**: 40–60h with AI assistance

## What this phase delivers

- Control plane binary (Rust) that can spin up one Docker container as an agent workspace
- Agent clones a monorepo, runs build/test pipeline, reports results
- Pipeline captures all failure modes: compile errors, build failures, Dockerfile issues, test failures, deployment failures
- Results written to a local state file (JSON) that the control plane reads
- Human can inspect state file or query it manually
- Agent publishes status updates (started, blocked, waiting, done, failed) via state file

## Non-goals for this phase

- No NATS
- No SurrealDB
- No dashboard
- No multiple agents
- No git commits or PRs
- No notifications

## Control Plane

Minimal Rust binary with two responsibilities:
1. Spin up a Docker container with the agent workspace
2. Poll the agent's state file and display current status in the terminal

## Agent Container

Single Docker image with all tooling installed (Node, Rust/Cargo, dotnet, playwright, git, etc.).

On start, agent:
1. Clones the monorepo
2. Reads `orchestration.toml` from repo root for build/run/test steps
3. Executes pipeline sequentially
4. Writes status to `/workspace/state.json` after each step

## orchestration.toml format
```toml
[services.backend]
install = "cargo build"
run = "cargo run"

[services.frontend]
install = "npm install"
build = "npm run build"
run = "npm run dev"

[tests]
e2e = "npx playwright test"
```

## State file format (state.json)
```json
{
  "status": "running | waiting_for_input | failed | done",
  "current_step": "backend.build",
  "steps": [
    { "name": "backend.install", "status": "success" },
    { "name": "backend.build", "status": "failed", "error": "..." }
  ],
  "waiting_for": null
}
```

## Human interaction

If agent sets `status: waiting_for_input` and `waiting_for: "approve_migration"`, operator updates state file manually or via control plane CLI to unblock.

## Port isolation

Agent runs all services on their default ports inside its own Docker network. No host port mapping needed unless operator wants direct access.

## Definition of done

- Control plane starts one agent container
- Agent runs full pipeline from clone to test
- All failure modes captured in state file
- Operator can see current status from terminal