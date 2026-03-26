# ADR-004: Docker Container Isolation per Agent

**Status**: Accepted

## Context

Each agent runs a full development stack (backend, frontend, database, Playwright tests). Multiple agents working simultaneously could conflict on:
- Ports (two frontends on :3000)
- File system (concurrent git operations on the same repo)
- Database state (migrations stomping each other)
- Process namespace (zombie processes from one agent affecting another)

Alternatives considered:
- **Shared host, different ports**: Requires port management, fragile, no filesystem isolation
- **VMs per agent**: Strong isolation but heavy — each VM needs its own OS image, slow to start
- **Nix/direnv per agent**: Filesystem isolation but no network or process isolation

## Decision

Each agent runs in its own Docker container with its own network namespace, filesystem, and process tree. The agent clones its own copy of the monorepo inside the container.

## Consequences

**Positive**:
- Complete port isolation — every agent uses default ports internally
- No shared filesystem — no git conflicts, no build artifact collisions
- Process isolation — a crashed agent doesn't affect others
- Clean teardown — `docker rm` removes everything
- Reproducible — same image, same environment every time
- Natural path to Kubernetes in Phase 4

**Negative**:
- Disk usage: each agent clones the full monorepo (~N copies)
- Cold start time: clone + install dependencies per container
- No shared build artifacts by default (mitigated by cache volumes in Phase 2)
- Docker daemon is a single point of failure on the host

**Mitigations**:
- Shared build cache volumes (cargo, npm, nuget) reduce install time after first agent
- Shallow clones (`--depth 1`) reduce clone time and disk usage
- Docker daemon reliability is acceptable for homelab/single-VM deployment
