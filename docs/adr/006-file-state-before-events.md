# ADR-006: File-Based State Before Event Streaming

**Status**: Accepted

## Context

Phase 1 needs agent status reporting. The full event system (NATS + SurrealDB) is the Phase 2 target. We need to decide how agents report their state in Phase 1 without over-engineering.

Alternatives considered:
- **Start with NATS immediately**: Gets event streaming from day one, but adds infrastructure complexity before the core pipeline loop is proven.
- **HTTP API on agent**: Agent exposes a status endpoint. Requires an HTTP server in the agent image, port management, and health checking.
- **Stdout/stderr capture**: Control plane reads agent container logs. Fragile parsing, no structured data, hard to query.

## Decision

In Phase 1, agents write structured JSON to `/workspace/state.json`. The control plane reads this file via Docker volume mount or `docker cp`. This is replaced by NATS events in Phase 2, but the state file is retained for human-blocking interactions (approval requests).

## Consequences

**Positive**:
- Zero infrastructure dependencies in Phase 1 — just Docker and a Rust binary
- Simple to debug — `cat state.json` shows agent status
- Proves the pipeline execution loop before adding messaging complexity
- Human can edit the state file directly to unblock an agent
- Clean incremental path: file → NATS events → SurrealDB persistence

**Negative**:
- Polling-based — control plane must periodically read the file
- No history — state file is overwritten, not appended (fixed in Phase 2 with event log)
- State file format may diverge from event schema if not careful

**Mitigations**:
- Design state.json fields to map directly to the Phase 2 event schema
- Poll interval of 1-2 seconds is sufficient for human observation
- State file is explicitly scoped to Phase 1; no long-term maintenance burden
