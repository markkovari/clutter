# ADR-001: Rust for the Control Plane

**Status**: Accepted

## Context

The control plane is the central orchestrator — it manages Docker containers, polls agent state, subscribes to NATS events, queries SurrealDB, and serves the dashboard API. It must be:

- Long-running and stable (runs on a homelab VM for days/weeks)
- Low resource overhead (sharing the VM with agent containers)
- Capable of async I/O (polling, event subscriptions, HTTP serving concurrently)
- Shipped as a single binary (simple deployment, no runtime dependencies)

Alternatives considered:
- **Go**: Strong concurrency, single binary, but weaker type system and error handling
- **TypeScript/Node**: Fast to prototype, but runtime overhead, GC pauses, and another dependency (Node) on the VM
- **Python**: Fastest prototyping, but GC, runtime dependency, and poor async story for long-running systems

## Decision

Use Rust for the control plane binary.

## Consequences

**Positive**:
- Single static binary — `scp` to VM and run, no package manager needed
- Minimal memory footprint (~5-15 MB) leaves resources for agent containers
- `tokio` provides battle-tested async runtime for concurrent I/O
- Strong type system catches orchestration bugs at compile time
- Excellent Docker, NATS, and SurrealDB client libraries exist

**Negative**:
- Slower iteration speed compared to TypeScript/Python during early prototyping
- Steeper learning curve if contributors are unfamiliar with Rust
- Compile times add friction during development

**Mitigations**:
- Use `cargo watch` for fast feedback during development
- Keep the control plane focused — complex UI logic stays in the TypeScript dashboard
