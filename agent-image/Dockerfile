FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive
# Auth provided via host mounts — no secrets baked in:
#   ~/.claude        → Claude Code session
#   ~/.config/gh     → GitHub CLI session (gh auth)

# Base tooling
RUN apt-get update && apt-get install -y \
    git curl ca-certificates build-essential jq unzip python3 \
    && rm -rf /var/lib/apt/lists/*

# Node.js LTS
RUN curl -fsSL https://deb.nodesource.com/setup_22.x | bash - \
    && apt-get install -y nodejs \
    && rm -rf /var/lib/apt/lists/*

# Rust toolchain
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
ENV PATH="/root/.cargo/bin:${PATH}"

# Docker CLI + Compose plugin (uses host Docker socket — no DinD needed)
RUN curl -fsSL https://download.docker.com/linux/ubuntu/gpg | gpg --dearmor -o /usr/share/keyrings/docker.gpg \
    && echo "deb [arch=$(dpkg --print-architecture) signed-by=/usr/share/keyrings/docker.gpg] https://download.docker.com/linux/ubuntu noble stable" \
       > /etc/apt/sources.list.d/docker.list \
    && apt-get update && apt-get install -y docker-ce-cli docker-compose-plugin \
    && rm -rf /var/lib/apt/lists/*

# kubectl — pin version to avoid flaky stable.txt lookups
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

# Claude CLI (claude-code)
RUN npm install -g @anthropic-ai/claude-code

# Git config for commits.
# Rewrite https://github.com/ → git@github.com: so all git operations
# use the mounted SSH key — no tokens or credentials needed at runtime.
RUN git config --global user.email "agent@clutter.local" \
    && git config --global user.name "Clutter Agent" \
    && git config --global url."git@github.com:".insteadOf "https://github.com/" \
    && git config --global core.sshCommand "ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null"

# gh CLI: use SSH for git operations so it also uses the mounted key.
RUN gh config set git_protocol ssh --host github.com 2>/dev/null || true

RUN mkdir -p /workspace /charts
WORKDIR /workspace

COPY agent-runner.sh /usr/local/bin/agent-runner
RUN chmod +x /usr/local/bin/agent-runner

ENTRYPOINT ["agent-runner"]
