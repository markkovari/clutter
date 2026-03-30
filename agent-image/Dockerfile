# ── Build agent-runner binary ──────────────────────────────────────────────────
FROM rust:slim AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config libssl-dev perl make && rm -rf /var/lib/apt/lists/*

WORKDIR /build

# Copy workspace root files
COPY Cargo.toml Cargo.lock ./

# Copy crate sources + stubs for other workspace members so Cargo resolves
COPY agent-runner/ agent-runner/
COPY agent-mcp/ agent-mcp/
COPY control-plane/Cargo.toml control-plane/Cargo.toml
COPY embedder/Cargo.toml embedder/Cargo.toml
COPY mcp-server/Cargo.toml mcp-server/Cargo.toml
RUN mkdir -p control-plane/src embedder/src mcp-server/src \
    && echo 'fn main() {}' > control-plane/src/main.rs \
    && echo '' > control-plane/src/lib.rs \
    && echo 'fn main() {}' > embedder/src/main.rs \
    && echo 'fn main() {}' > mcp-server/src/main.rs

RUN cargo build --release -p clutter-agent-runner -p clutter-agent-mcp

# ── Runtime image ─────────────────────────────────────────────────────────────
FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive

# Base tooling
RUN apt-get update && apt-get install -y \
    git curl ca-certificates build-essential jq unzip python3 \
    && rm -rf /var/lib/apt/lists/*

# Node.js LTS
RUN curl -fsSL https://deb.nodesource.com/setup_22.x | bash - \
    && apt-get install -y nodejs \
    && rm -rf /var/lib/apt/lists/*

# Rust toolchain (needed by claude for some operations)
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
ENV PATH="/root/.cargo/bin:${PATH}"

# Docker CLI + Compose plugin
RUN curl -fsSL https://download.docker.com/linux/ubuntu/gpg | gpg --dearmor -o /usr/share/keyrings/docker.gpg \
    && echo "deb [arch=$(dpkg --print-architecture) signed-by=/usr/share/keyrings/docker.gpg] https://download.docker.com/linux/ubuntu noble stable" \
       > /etc/apt/sources.list.d/docker.list \
    && apt-get update && apt-get install -y docker-ce-cli docker-compose-plugin \
    && rm -rf /var/lib/apt/lists/*

# kubectl
RUN ARCH=$(dpkg --print-architecture) \
    && curl -fsSL "https://dl.k8s.io/release/v1.30.3/bin/linux/${ARCH}/kubectl" \
       -o /usr/local/bin/kubectl \
    && chmod +x /usr/local/bin/kubectl \
    && kubectl version --client

# Helm
RUN curl -fsSL https://raw.githubusercontent.com/helm/helm/main/scripts/get-helm-3 | bash

# GitHub CLI
RUN curl -fsSL https://cli.github.com/packages/githubcli-archive-keyring.gpg \
    | dd of=/usr/share/keyrings/githubcli-archive-keyring.gpg \
    && echo "deb [arch=$(dpkg --print-architecture) signed-by=/usr/share/keyrings/githubcli-archive-keyring.gpg] https://cli.github.com/packages stable main" \
       > /etc/apt/sources.list.d/github-cli.list \
    && apt-get update && apt-get install -y gh \
    && rm -rf /var/lib/apt/lists/*

# NATS CLI
RUN ARCH=$(dpkg --print-architecture) \
    && curl -fsSL "https://github.com/nats-io/natscli/releases/download/v0.1.6/nats-0.1.6-linux-${ARCH}.zip" \
       -o /tmp/nats.zip 2>/dev/null \
    || curl -fsSL "https://github.com/nats-io/natscli/releases/download/v0.1.6/nats-0.1.6-linux-amd64.zip" \
       -o /tmp/nats.zip \
    && unzip /tmp/nats.zip -d /tmp/nats \
    && mv /tmp/nats/nats-*/nats /usr/local/bin/nats \
    && rm -rf /tmp/nats /tmp/nats.zip

# Claude CLI
RUN npm install -g @anthropic-ai/claude-code

# Create a non-root user so --dangerously-skip-permissions works in Claude.
RUN groupadd -g 999 docker 2>/dev/null || true \
    && useradd -m -s /bin/bash -G docker agent \
    && mkdir -p /workspace /charts /home/agent/.ssh /home/agent/.claude \
    && chown -R agent:agent /workspace /charts /home/agent

# Git config (set for both root and agent user)
RUN git config --global user.email "agent@clutter.local" \
    && git config --global user.name "Clutter Agent" \
    && git config --global url."git@github.com:".insteadOf "https://github.com/" \
    && git config --global core.sshCommand "ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null" \
    && cp /root/.gitconfig /home/agent/.gitconfig \
    && chown agent:agent /home/agent/.gitconfig

RUN gh config set git_protocol ssh --host github.com 2>/dev/null || true

WORKDIR /workspace

# Copy the Rust binaries
COPY --from=builder /build/target/release/agent-runner /usr/local/bin/agent-runner
COPY --from=builder /build/target/release/agent-mcp /usr/local/bin/agent-mcp

# Configure agent-mcp as an MCP server for Claude inside the container
RUN mkdir -p /home/agent/.claude && \
    echo '{"mcpServers":{"k8s":{"command":"agent-mcp"}}}' > /home/agent/.claude/settings.local.json && \
    chown -R agent:agent /home/agent/.claude

USER agent
ENTRYPOINT ["agent-runner"]
