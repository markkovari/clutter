# orchestration.toml Specification

The `orchestration.toml` file lives at the root of the target monorepo. It defines the pipeline that agents execute: which services to build/run and which tests to execute.

## Schema

```toml
# Required: at least one service or test section

[services.<name>]
install = "command"         # Optional. Install dependencies
build = "command"           # Optional. Compile / bundle
run = "command"             # Optional. Start the service
test = "command"            # Optional. Run service-specific tests
health_check = "command"    # Optional. Verify service is healthy after `run`
working_dir = "path"        # Optional. Relative path from repo root. Default: "."
timeout = 120               # Optional. Seconds per step. Default: 120
env = { KEY = "value" }     # Optional. Extra environment variables for this service

[tests.<name>]
command = "command"          # Required. Test runner command
working_dir = "path"        # Optional. Relative path from repo root. Default: "."
timeout = 300                # Optional. Seconds. Default: 300
depends_on = ["service"]     # Optional. Services that must be running before this test
env = { KEY = "value" }      # Optional. Extra environment variables
```

## Field Details

### `[services.<name>]`

Defines a buildable/runnable service. The `<name>` is freeform (e.g., `backend`, `frontend`, `database`, `worker`).

| Field | Type | Required | Default | Description |
|-------|------|----------|---------|-------------|
| `install` | string | no | — | Dependency installation command (e.g., `npm install`, `cargo fetch`) |
| `build` | string | no | — | Build/compile command (e.g., `npm run build`, `cargo build --release`) |
| `run` | string | no | — | Start the service (e.g., `npm run dev`, `cargo run`) |
| `test` | string | no | — | Service-specific test command (e.g., `cargo test`) |
| `health_check` | string | no | — | Command to verify service is ready (e.g., `curl -f http://localhost:3000/health`) |
| `working_dir` | string | no | `"."` | Directory to run commands in, relative to repo root |
| `timeout` | integer | no | `120` | Maximum seconds per step before the agent marks it as failed |
| `env` | table | no | `{}` | Additional environment variables passed to all commands in this service |

### `[tests.<name>]`

Defines a test suite. The `<name>` is freeform (e.g., `e2e`, `unit`, `integration`).

| Field | Type | Required | Default | Description |
|-------|------|----------|---------|-------------|
| `command` | string | **yes** | — | The test runner command |
| `working_dir` | string | no | `"."` | Directory to run the command in |
| `timeout` | integer | no | `300` | Maximum seconds before the agent marks this test as failed |
| `depends_on` | array | no | `[]` | Service names that must be running (via `run`) before this test starts |
| `env` | table | no | `{}` | Additional environment variables |

## Execution Order

1. **Services — install**: All `install` commands run sequentially in definition order
2. **Services — build**: All `build` commands run sequentially in definition order
3. **Services — run**: All `run` commands start sequentially (backgrounded, not blocking)
4. **Services — health_check**: If defined, wait for health check to pass before proceeding
5. **Tests**: Run in definition order. Each test's `depends_on` services must be running and healthy

If any step fails, the agent stops execution and reports the failure in its state file. Steps without a defined command are skipped.

## Environment Variables

Environment variables are resolved in this order (later wins):
1. Container-level environment (set by control plane)
2. Service/test-level `env` table
3. System `PATH` and standard variables

## Examples

### Rust Backend + React Frontend

```toml
[services.backend]
install = "cargo fetch"
build = "cargo build"
run = "cargo run"
test = "cargo test"
health_check = "curl -sf http://localhost:8080/health"
working_dir = "backend"
timeout = 180

[services.frontend]
install = "npm ci"
build = "npm run build"
run = "npm run dev"
health_check = "curl -sf http://localhost:3000"
working_dir = "frontend"

[tests.e2e]
command = "npx playwright test"
working_dir = "tests"
timeout = 600
depends_on = ["backend", "frontend"]

[tests.unit]
command = "npm test"
working_dir = "frontend"
```

### Node.js Fullstack

```toml
[services.api]
install = "npm ci"
build = "npm run build"
run = "npm start"
health_check = "curl -sf http://localhost:4000/healthz"
working_dir = "packages/api"
env = { NODE_ENV = "test", DATABASE_URL = "postgres://localhost:5432/test" }

[services.web]
install = "npm ci"
build = "npm run build"
run = "npm run dev"
working_dir = "packages/web"

[tests.integration]
command = "npm run test:integration"
working_dir = "packages/api"
timeout = 300
depends_on = ["api"]

[tests.e2e]
command = "npx playwright test"
working_dir = "packages/e2e"
timeout = 600
depends_on = ["api", "web"]
```

### .NET + Angular

```toml
[services.api]
install = "dotnet restore"
build = "dotnet build"
run = "dotnet run"
health_check = "curl -sf http://localhost:5000/health"
working_dir = "src/Api"
timeout = 180

[services.frontend]
install = "npm ci"
build = "npx ng build"
run = "npx ng serve"
working_dir = "src/Frontend"

[tests.unit-api]
command = "dotnet test"
working_dir = "tests/Api.Tests"

[tests.e2e]
command = "npx playwright test"
working_dir = "tests/e2e"
depends_on = ["api", "frontend"]
timeout = 600
```

## Extension Points (Phase 2+)

These fields are reserved for future phases and ignored if present in Phase 1:

```toml
[services.backend]
# Phase 2: Event hooks
on_success = "nats.publish agent.pipeline.success"
on_failure = "nats.publish agent.pipeline.failure"

# Phase 3: Resource hints for scheduling
resources = { cpu = 2, memory = "2Gi" }

# Phase 4: Cache configuration
cache_paths = ["target/", "node_modules/"]
```
