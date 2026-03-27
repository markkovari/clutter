# ── Build stage ───────────────────────────────────────────────────────────────
FROM rust:1.82-slim AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*

WORKDIR /build

# Cache dependency compilation separately from source
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && echo 'fn main() {}' > src/main.rs && \
    cargo build --release --bin clutter-control-plane 2>/dev/null || true && \
    rm -f src/main.rs

COPY src ./src
COPY tests ./tests
RUN cargo build --release --bin clutter-control-plane

# ── Runtime stage ──────────────────────────────────────────────────────────────
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates libssl3 && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/target/release/clutter-control-plane /usr/local/bin/

# Static dashboard assets (optional — served by tower-http if present)
COPY static /static 2>/dev/null || true

EXPOSE 3001

ENTRYPOINT ["clutter-control-plane"]
CMD ["serve", "--port", "3001"]
