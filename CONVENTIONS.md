# Conventions

## Git

### Commits

- **Atomic**: Each commit does exactly one thing. If you can split it, split it.
- **Conventional Commits**: `<type>(<scope>): <description>`

Types:
- `feat` — new feature
- `fix` — bug fix
- `refactor` — code restructuring, no behavior change
- `chore` — tooling, deps, config
- `docs` — documentation only
- `test` — adding or updating tests
- `ci` — CI/CD changes
- `style` — formatting, whitespace (no logic change)

Scopes: `dashboard`, `control-plane`, `agent-runner`, `agent-image`, `embedder`, `helm`, `docs`

Examples:
```
feat(dashboard): add knowledge search panel
fix(control-plane): handle null attempts in task records
chore(dashboard): add shadcn/ui + tailwind + react-query
refactor(dashboard): extract task detail into separate component
```

### Branches

- `feat/<description>` — features
- `fix/<description>` — bug fixes
- `docs/<description>` — documentation
- `chore/<description>` — tooling/config

## Code

### Dashboard (React/TypeScript)

- React Query for server state
- shadcn/ui for components
- Tailwind CSS for styling
- Mobile-first responsive design
- Big, readable fonts and touch-friendly targets (min 44px)

### Control Plane (Rust)

- Axum for HTTP/WebSocket
- SurrealDB for persistence
- NATS for event streaming
- `anyhow` for error handling
