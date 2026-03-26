# ADR-002: SurrealDB Over PostgreSQL

**Status**: Accepted

## Context

The system needs both structured storage (events, tasks, agent metadata) and vector search (knowledge layer for semantic queries). Traditional approach would be PostgreSQL + pgvector, or PostgreSQL + a separate vector database (Pinecone, Qdrant, etc.).

Requirements:
- Store structured event data with relational queries
- Store vector embeddings for semantic search across agent conversations
- LIVE queries for real-time task queue notifications (Phase 3)
- Runs locally in Docker with minimal configuration
- Single data store preferred to reduce operational complexity

## Decision

Use SurrealDB as the single database for both structured and vector storage.

## Consequences

**Positive**:
- One database instead of two — simpler deployment, backup, and operations
- Native vector search eliminates need for a separate vector DB
- LIVE queries provide built-in pub/sub for the task queue, reducing NATS dependency in Phase 3
- Schemaful tables give relational guarantees where needed
- Embedded mode available for Phase 1 (no separate server process)
- SurrealQL is expressive and familiar to SQL users

**Negative**:
- Less mature than PostgreSQL — smaller community, fewer battle-tested production deployments
- Vector search performance may not match dedicated vector databases at scale
- Fewer ORMs and tooling compared to PostgreSQL ecosystem
- If SurrealDB has bugs or limitations, migration cost is higher than with Postgres

**Mitigations**:
- Phase 1–2 data volumes are small; performance risk is low
- If vector search becomes a bottleneck in Phase 4, the embedder can be pointed at a dedicated vector DB without changing agent code
- SurrealDB's Rust SDK is first-party, well-maintained
