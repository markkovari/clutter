# Contributing

Guidelines for working in this repository — for both humans and AI agents.

## Repository Structure

```
clutter/
├── docs/
│   ├── README.md               # Project overview and phase links
│   ├── ARCHITECTURE.md         # System design and data flows
│   ├── GLOSSARY.md             # Term definitions
│   ├── ORCHESTRATION_SPEC.md   # orchestration.toml schema
│   ├── CONTRIBUTING.md         # This file
│   ├── PHASE_1.md              # Phase 1 spec
│   ├── PHASE_2.md              # Phase 2 spec
│   ├── PHASE_3.md              # Phase 3 spec
│   ├── PHASE_4.md              # Phase 4 spec
│   └── adr/                    # Architecture Decision Records
│       ├── 001-rust-control-plane.md
│       ├── 002-surrealdb-over-postgres.md
│       ├── 003-nats-event-bus.md
│       ├── 004-docker-isolation.md
│       ├── 005-monorepo-pattern.md
│       └── 006-file-state-before-events.md
├── control-plane/              # Rust binary (Phase 1+)
├── agent-image/                # Docker image definition (Phase 1+)
├── dashboard/                  # React UI (Phase 3+)
└── docker-compose.yml          # Local orchestration (Phase 2+)
```

> Directories listed but not yet created will be added as implementation begins.

## Branch Naming

| Who | Pattern | Example |
|-----|---------|---------|
| Human — feature | `feat/<short-description>` | `feat/control-plane-init` |
| Human — fix | `fix/<short-description>` | `fix/state-polling-timeout` |
| Human — docs | `docs/<short-description>` | `docs/adr-007-caching` |
| Agent (Phase 3+) | `agent/<agent-id>/<task-id>` | `agent/agent-1/task-abc123` |

## Commit Messages

Use [Conventional Commits](https://www.conventionalcommits.org/):

```
<type>(<scope>): <description>

[optional body]
```

Types: `feat`, `fix`, `docs`, `refactor`, `test`, `chore`, `ci`

Scopes: `control-plane`, `agent`, `dashboard`, `docs`, `docker`

Examples:
```
feat(control-plane): add Docker container lifecycle management
fix(agent): handle clone failure when repo is private
docs(adr): add ADR-007 for build cache strategy
test(control-plane): add integration test for state polling
```

## Pull Request Flow

1. Create a branch from `main` following the naming convention above
2. Make changes, commit with conventional commit messages
3. Push and open a PR against `main`
4. PR description should include: what changed, why, and how to test
5. At least one human review required before merge
6. Squash merge to keep `main` history clean

For agent-created PRs (Phase 3+):
- The control plane creates the PR automatically after an agent completes its task
- PR title follows the format: `[agent-1] feat(backend): implement user auth`
- PR body includes the task description, steps taken, and test results
- Human reviews and merges as usual

## Adding a New Service to orchestration.toml

See [ORCHESTRATION_SPEC.md](./ORCHESTRATION_SPEC.md) for the full schema. Quick steps:

1. Add a `[services.<name>]` section with at least one command (`install`, `build`, `run`, or `test`)
2. Set `working_dir` if the service lives in a subdirectory
3. If the service needs to be running for tests, add its name to the relevant `[tests.<name>].depends_on` array
4. If the service exposes a port, add a `health_check` command

## Running the Control Plane Locally

> These instructions will be updated as Phase 1 implementation progresses.

Prerequisites:
- Rust toolchain (stable)
- Docker Engine running

```bash
cd control-plane
cargo build
cargo run -- --config ../path-to-target-repo
```

## Adding an ADR

1. Create `docs/adr/NNN-short-title.md` where NNN is the next available number
2. Use the format: Title, Status (Proposed/Accepted/Deprecated/Superseded), Context, Decision, Consequences
3. Link it from `docs/README.md`

## Terminology

See [GLOSSARY.md](./GLOSSARY.md) for authoritative term definitions. If you introduce a new term in documentation, add it to the glossary.
