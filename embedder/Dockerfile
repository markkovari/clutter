# ── Build stage ───────────────────────────────────────────────────────────────
FROM rust:slim AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config libssl-dev perl make && rm -rf /var/lib/apt/lists/*

WORKDIR /build

# Copy workspace root files
COPY Cargo.toml Cargo.lock ./

# Copy crate manifests for dependency caching
COPY embedder/Cargo.toml embedder/Cargo.toml
COPY control-plane/Cargo.toml control-plane/Cargo.toml
COPY agent-runner/Cargo.toml agent-runner/Cargo.toml
COPY mcp-server/Cargo.toml mcp-server/Cargo.toml
COPY agent-mcp/Cargo.toml agent-mcp/Cargo.toml

# Create stubs so the workspace resolves and dependencies can be cached
RUN mkdir -p embedder/src control-plane/src agent-runner/src mcp-server/src agent-mcp/src \
    && echo 'fn main() {}' > embedder/src/main.rs \
    && echo 'fn main() {}' > control-plane/src/main.rs \
    && echo '' > control-plane/src/lib.rs \
    && echo 'fn main() {}' > agent-runner/src/main.rs \
    && echo 'fn main() {}' > mcp-server/src/main.rs \
    && echo 'fn main() {}' > agent-mcp/src/main.rs \
    && cargo build --release -p clutter-embedder 2>/dev/null || true \
    && rm -rf embedder/src control-plane/src agent-runner/src

# Copy actual source
COPY embedder/src embedder/src
RUN cargo build --release --bin clutter-embedder

# ── Runtime stage ─────────────────────────────────────────────────────────────
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates libssl3 && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/target/release/clutter-embedder /usr/local/bin/

ENTRYPOINT ["clutter-embedder"]
