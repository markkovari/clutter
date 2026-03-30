# ── Build stage ───────────────────────────────────────────────────────────────
FROM rust:slim AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config libssl-dev perl make && rm -rf /var/lib/apt/lists/*

WORKDIR /build

# Copy workspace root files
COPY Cargo.toml Cargo.lock ./

# Copy crate manifests for dependency caching
COPY control-plane/Cargo.toml control-plane/Cargo.toml
COPY agent-runner/Cargo.toml agent-runner/Cargo.toml
COPY embedder/Cargo.toml embedder/Cargo.toml
COPY mcp-server/Cargo.toml mcp-server/Cargo.toml
COPY agent-mcp/Cargo.toml agent-mcp/Cargo.toml

# Create stubs so the workspace resolves and dependencies can be cached
RUN mkdir -p control-plane/src agent-runner/src embedder/src mcp-server/src agent-mcp/src \
    && echo 'fn main() {}' > control-plane/src/main.rs \
    && echo '' > control-plane/src/lib.rs \
    && echo 'fn main() {}' > agent-runner/src/main.rs \
    && echo 'fn main() {}' > embedder/src/main.rs \
    && echo 'fn main() {}' > mcp-server/src/main.rs \
    && echo 'fn main() {}' > agent-mcp/src/main.rs \
    && cargo build --release --bin clutter-control-plane 2>/dev/null || true \
    && rm -rf control-plane/src agent-runner/src embedder/src

# Copy actual source
COPY control-plane/src control-plane/src
COPY control-plane/tests control-plane/tests
RUN cargo build --release --bin clutter-control-plane

# ── Runtime stage ──────────────────────────────────────────────────────────────
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates libssl3 && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/target/release/clutter-control-plane /usr/local/bin/

# Static dashboard assets (served by tower-http if present)
COPY control-plane/static /static

EXPOSE 3001

ENTRYPOINT ["clutter-control-plane"]
CMD ["serve", "--port", "3001"]
