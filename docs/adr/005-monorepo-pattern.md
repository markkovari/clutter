# ADR-005: Monorepo with Branch-per-Agent

**Status**: Accepted

## Context

Agents produce code changes that need to be reviewed and merged. The git workflow must support:
- Multiple agents working on the same codebase simultaneously
- No git conflicts between concurrent agent operations
- Clear attribution of which agent produced which changes
- Human review before merging to main

Alternatives considered:
- **Polyrepo**: Each service in its own repo. Agents work on separate repos, reducing conflicts. But drift between services, harder integration testing, and more complex orchestration.
- **Monorepo with shared working tree**: Agents share a single clone with different branches. Risk of checkout conflicts, index corruption, and worktree management complexity.
- **Fork-per-agent**: Each agent forks the repo. Clean isolation but heavy and complex PR flow.

## Decision

Use a monorepo pattern where each agent clones its own copy and commits to a dedicated feature branch (`agent/<agent-id>/<task-id>`). The control plane creates PRs from agent branches to main.

## Consequences

**Positive**:
- Single source of truth — all services versioned together, no drift
- Agents can run full integration tests (frontend + backend + e2e) from one repo
- Branch naming convention makes agent work traceable
- Control plane can detect file-path overlaps across agent branches before merge
- Standard PR review flow — humans review agent PRs like any other

**Negative**:
- Large monorepos increase clone time per agent
- Merge conflicts are possible if two agents modify the same files
- Monorepo tooling (build caching, selective testing) becomes important at scale

**Mitigations**:
- Shallow clones reduce clone overhead
- Conflict detection (Phase 3) warns before agents waste work on overlapping files
- Task assignment can account for file-level ownership to reduce conflicts
