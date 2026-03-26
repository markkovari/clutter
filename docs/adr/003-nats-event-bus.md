# ADR-003: NATS as the Event Bus

**Status**: Accepted

## Context

Agents need to publish pipeline events (started, failed, done) and the control plane needs to subscribe to them in real-time. In Phase 3, events expand to include task claims, conflict warnings, and knowledge layer updates.

Requirements:
- Lightweight — runs alongside agents on a single VM
- At-least-once delivery for pipeline events
- Pub/sub pattern with subject-based routing
- JetStream for persistence (replay missed events after control plane restart)
- Low latency for real-time dashboard updates

Alternatives considered:
- **Redis Pub/Sub**: No persistence — missed messages are lost. Streams API exists but Redis is heavier and serves a different primary purpose.
- **Kafka**: Overkill for this scale. Heavy operational burden, JVM dependency, designed for massive throughput we don't need.
- **RabbitMQ**: Capable but heavier than NATS, Erlang runtime, more complex configuration for simple pub/sub.

## Decision

Use NATS with JetStream for event streaming.

## Consequences

**Positive**:
- Single ~20MB binary, starts in milliseconds
- JetStream provides persistent streams with replay capability
- Subject-based routing maps naturally to event types (`agent.*.pipeline.*`, `task.*`)
- Built-in request/reply for control plane → agent commands in later phases
- Excellent Rust client (`async-nats`)
- Trivial Docker Compose setup

**Negative**:
- JetStream configuration requires understanding streams, consumers, and subjects
- Less community tooling for monitoring compared to Kafka
- If we outgrow NATS (unlikely at this scale), migration would require adapter layer

**Mitigations**:
- Start with simple subjects and a single stream; add complexity only when needed
- NATS has a built-in monitoring endpoint and `nats-top` CLI tool
