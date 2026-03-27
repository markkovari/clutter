#!/usr/bin/env bash
# Clutter agent runner — K8s / Helm + Playwright loop
#
# Flow:
#   clone → claude implements task + tests →
#   helm upgrade --install → helm test (runs Playwright/unit tests inside cluster) →
#   (claude fixes → redeploy → retest)* →
#   commit → push → gh pr create → report PR to control plane
#
# Required env:
#   REPO_URL            — git repo to clone
#   TASK_DESCRIPTION    — what the agent should do
#
# Auth:
#   ~/.claude           — mounted read-only from host (no ANTHROPIC_API_KEY needed)
#   ~/.kube/config      — mounted read-only from host (OrbStack / any cluster)
#
# Optional env:
#   AGENT_ID            — default: agent-1
#   TASK_ID             — default: task-<epoch>
#   NATS_URL            — for event streaming
#   GIT_BRANCH          — branch name (default: agent-{id}/{slug})
#   MAX_RETRIES         — max fix iterations (default: 5)
#   CONTROL_PLANE_URL   — for streaming conversation back
#   GIT_TOKEN           — GitHub token for push + PR
#   HELM_CHART          — chart path/name (default: /charts/clutter-app)
#   HELM_VALUES         — values file override inside repo (optional)
#   K8S_NAMESPACE       — override namespace (default: clutter-agent-{AGENT_ID})
#   IMAGE_REGISTRY      — image registry prefix (default: registry.local)

set -euo pipefail

WORKSPACE="/workspace"
REPO_DIR="$WORKSPACE/repo"
STATE_FILE="$WORKSPACE/state.json"
CONV_LOG="$WORKSPACE/conversation.jsonl"

AGENT_ID="${AGENT_ID:-agent-1}"
TASK_ID="${TASK_ID:-task-$(date +%s)}"
NATS_URL="${NATS_URL:-}"
MAX_RETRIES="${MAX_RETRIES:-5}"
CONTROL_PLANE_URL="${CONTROL_PLANE_URL:-}"
GIT_TOKEN="${GIT_TOKEN:-}"
HELM_CHART="${HELM_CHART:-/charts/clutter-app}"
HELM_VALUES="${HELM_VALUES:-}"
K8S_NAMESPACE="${K8S_NAMESPACE:-clutter-agent-${AGENT_ID}}"
IMAGE_REGISTRY="${IMAGE_REGISTRY:-registry.internal}"   # OrbStack local registry

SLUG=$(echo "${TASK_DESCRIPTION:-task}" | tr '[:upper:]' '[:lower:]' | tr -cs 'a-z0-9' '-' | cut -c1-40 | sed 's/-$//')
GIT_BRANCH="${GIT_BRANCH:-${AGENT_ID}/${SLUG}}"

STARTED_AT=$(date -u +"%Y-%m-%dT%H:%M:%SZ")
STEPS_JSON="[]"

# ── Helpers ───────────────────────────────────────────────────────────────────

log() { echo "[$(date -u +%H:%M:%S)] $*"; }

publish_event() {
    local stage="$1" status="$2" error="${3:-}"
    [ -z "$NATS_URL" ] && return 0
    local now; now=$(date -u +"%Y-%m-%dT%H:%M:%SZ")
    local error_field="null"
    [ -n "$error" ] && error_field="\"$(printf '%s' "$error" | head -c 500 | tr '\n' ' ' | sed 's/"/\\"/g')\""
    nats pub "agent.${AGENT_ID}.pipeline" \
        "{\"agent_id\":\"$AGENT_ID\",\"task_id\":\"$TASK_ID\",\"stage\":\"$stage\",\"status\":\"$status\",\"error\":$error_field,\"timestamp\":\"$now\"}" \
        --server "$NATS_URL" 2>/dev/null || true
}

stream_conversation() {
    local role="$1" content="$2"
    local now; now=$(date -u +"%Y-%m-%dT%H:%M:%SZ")
    local payload
    payload=$(printf '{"agent_id":"%s","task_id":"%s","role":"%s","content":%s,"timestamp":"%s"}' \
        "$AGENT_ID" "$TASK_ID" "$role" \
        "$(printf '%s' "$content" | python3 -c 'import json,sys; print(json.dumps(sys.stdin.read()))')" \
        "$now")
    echo "$payload" >> "$CONV_LOG"
    if [ -n "$CONTROL_PLANE_URL" ]; then
        curl -sf -X POST "$CONTROL_PLANE_URL/api/conversation" \
            -H "Content-Type: application/json" \
            -d "$payload" 2>/dev/null || true
    fi
    [ -n "$NATS_URL" ] && nats pub "agent.${AGENT_ID}.conversation" "$payload" \
        --server "$NATS_URL" 2>/dev/null || true
}

write_state() {
    local status="$1" current_step="${2:-null}" iteration="${3:-0}"
    cat > "$STATE_FILE" <<EOF
{
  "status": "$status",
  "current_step": $([ "$current_step" = "null" ] && echo "null" || echo "\"$current_step\""),
  "steps": $STEPS_JSON,
  "waiting_for": null,
  "iteration": $iteration,
  "started_at": "$STARTED_AT",
  "finished_at": $([ "$status" = "done" ] || [ "$status" = "failed" ] && echo "\"$(date -u +"%Y-%m-%dT%H:%M:%SZ")\"" || echo "null")
}
EOF
}

add_step() {
    local name="$1" status="$2" error="${3:-}" duration="${4:-}"
    local error_field="" duration_field=""
    [ -n "$error" ] && error_field=", \"error\": \"$(printf '%s' "$error" | head -c 500 | tr '\n' ' ' | sed 's/"/\\"/g')\""
    [ -n "$duration" ] && duration_field=", \"duration_secs\": $duration"
    local step_json="{\"name\": \"$name\", \"status\": \"$status\"$error_field$duration_field}"
    if [ "$STEPS_JSON" = "[]" ]; then STEPS_JSON="[$step_json]"
    else STEPS_JSON="${STEPS_JSON%]},$step_json]"; fi
}

fail() {
    local step="$1" msg="$2"
    add_step "$step" "failed" "$msg"
    write_state "failed" "$step"
    publish_event "$step" "failed" "$msg"
    stream_conversation "system" "FAILED at $step: $msg"
    log "FATAL: $msg"
    exit 1
}

claude_run() {
    local prompt="$1"
    stream_conversation "user" "$prompt"
    local response
    response=$(claude --print \
        --allowedTools "Bash,Read,Write,Edit,Glob,Grep" \
        --max-turns 30 \
        "$prompt" 2>&1) || true
    stream_conversation "assistant" "$response"
    echo "$response"
}

# ── Main ──────────────────────────────────────────────────────────────────────

mkdir -p "$WORKSPACE"
write_state "starting"
log "Agent $AGENT_ID — task: ${TASK_DESCRIPTION:-<no description>}"
log "Repo: ${REPO_URL:-<none>}"

# ── 1. Clone ──────────────────────────────────────────────────────────────────
write_state "cloning" "clone"
publish_event "clone" "started"
t0=$(date +%s)

[ -z "${REPO_URL:-}" ] && fail "clone" "REPO_URL is not set"

CLONE_URL="$REPO_URL"
[ -n "$GIT_TOKEN" ] && CLONE_URL=$(echo "$REPO_URL" | sed "s|https://|https://${GIT_TOKEN}@|")

clone_out=$(git clone --depth 50 "$CLONE_URL" "$REPO_DIR" 2>&1) \
    || fail "clone" "$clone_out"

add_step "clone" "success" "" "$(($(date +%s) - t0))"
publish_event "clone" "success"
log "Cloned $REPO_URL"

cd "$REPO_DIR"
git checkout -b "$GIT_BRANCH" 2>/dev/null || git checkout "$GIT_BRANCH" 2>/dev/null || true

# ── 2. Provision K8s namespace ────────────────────────────────────────────────
write_state "running" "k8s.provision"
publish_event "k8s.provision" "started"

kubectl create namespace "$K8S_NAMESPACE" 2>/dev/null || true
kubectl label namespace "$K8S_NAMESPACE" \
    "clutter/agent-id=$AGENT_ID" \
    "clutter/managed=true" \
    --overwrite 2>/dev/null || true

add_step "k8s.provision" "success"
publish_event "k8s.provision" "success"
log "Namespace ready: $K8S_NAMESPACE"

# ── 3. Query knowledge layer ──────────────────────────────────────────────────
knowledge_context="[]"
if [ -n "$CONTROL_PLANE_URL" ]; then
    knowledge_context=$(curl -sf \
        "$CONTROL_PLANE_URL/api/knowledge/search?q=$(python3 -c "import urllib.parse,sys; print(urllib.parse.quote(sys.argv[1]))" "$TASK_DESCRIPTION")&limit=5" \
        2>/dev/null || echo "[]")
fi
add_step "knowledge.query" "success"
publish_event "knowledge.query" "success"

# ── 4. Claude implements the task ─────────────────────────────────────────────
write_state "running" "claude.implement"
publish_event "claude.implement" "started"
t0=$(date +%s)

# Detect what helm values file to use
DETECTED_VALUES=""
if [ -n "$HELM_VALUES" ] && [ -f "$REPO_DIR/$HELM_VALUES" ]; then
    DETECTED_VALUES="$REPO_DIR/$HELM_VALUES"
elif [ -f "$REPO_DIR/helm-values.yaml" ]; then
    DETECTED_VALUES="$REPO_DIR/helm-values.yaml"
elif [ -f "$REPO_DIR/values.yaml" ]; then
    DETECTED_VALUES="$REPO_DIR/values.yaml"
fi

IMPLEMENT_PROMPT=$(cat <<PROMPT
You are an autonomous software agent working inside a K8s-based CI loop.

Your task:
<task>
${TASK_DESCRIPTION}
</task>

Relevant knowledge from previous tasks:
<knowledge>
${knowledge_context}
</knowledge>

The repository has been cloned to: ${REPO_DIR}
Your working branch: ${GIT_BRANCH}
K8s namespace: ${K8S_NAMESPACE}
Helm chart: ${HELM_CHART}
${DETECTED_VALUES:+Helm values file: $DETECTED_VALUES}

After this step the loop will:
1. Build a Docker image from the repo Dockerfile (tag: ${IMAGE_REGISTRY}/${K8S_NAMESPACE}/app:<sha>)
2. Run \`helm upgrade --install\` with the app image
3. Run \`helm test\` — the test pod runs the test suite inside the cluster

Please:
1. Read the existing code structure
2. Implement the task
3. Write tests that will pass when run inside the cluster as a helm test pod
   - For Playwright: tests should hit \`http://app.${K8S_NAMESPACE}.svc.cluster.local\`
   - For unit tests: they run directly in the test container
4. If the repo has no helm-values.yaml, create one that sets test.enabled=true and test.command appropriately
5. Do NOT commit — just make the changes

Reply with a brief summary of what you changed.
PROMPT
)

impl_response=$(claude_run "$IMPLEMENT_PROMPT")
add_step "claude.implement" "success" "" "$(($(date +%s) - t0))"
publish_event "claude.implement" "success"
log "Implementation complete: $(echo "$impl_response" | head -2)"

# ── 5. Build Docker image ─────────────────────────────────────────────────────
write_state "running" "docker.build"
publish_event "docker.build" "started"
t0=$(date +%s)

SHA=$(cd "$REPO_DIR" && git rev-parse --short HEAD 2>/dev/null || date +%s)
IMAGE_TAG="${IMAGE_REGISTRY}/${K8S_NAMESPACE}/app:${AGENT_ID}-${SHA}"

if [ -f "$REPO_DIR/Dockerfile" ]; then
    build_out=$(docker build -t "$IMAGE_TAG" "$REPO_DIR" 2>&1) \
        || fail "docker.build" "$build_out"
    # Push to OrbStack's local registry so K8s can pull it
    docker push "$IMAGE_TAG" 2>&1 || true
    add_step "docker.build" "success" "" "$(($(date +%s) - t0))"
    publish_event "docker.build" "success"
    log "Image built: $IMAGE_TAG"
else
    # No Dockerfile — skip build, use test-only pod with a base image
    IMAGE_TAG="node:22-alpine"
    add_step "docker.build" "skipped"
    log "No Dockerfile — using base image for test pod"
fi

IMAGE_REPO=$(echo "$IMAGE_TAG" | cut -d: -f1)
IMAGE_VER=$(echo "$IMAGE_TAG" | cut -d: -f2)

# ── 6. Helm deploy + test loop ────────────────────────────────────────────────
iteration=0
test_passed=false

while [ "$iteration" -lt "$MAX_RETRIES" ]; do
    iteration=$((iteration + 1))
    log "=== Iteration $iteration / $MAX_RETRIES ==="
    write_state "running" "helm.deploy" "$iteration"
    publish_event "iteration.${iteration}" "started"

    # 6a. Helm upgrade --install
    helm_args=(
        upgrade --install app "$HELM_CHART"
        --namespace "$K8S_NAMESPACE"
        --wait --timeout 5m
        --set "app.image.repository=${IMAGE_REPO}"
        --set "app.image.tag=${IMAGE_VER}"
        --set "test.enabled=true"
    )
    [ -n "$DETECTED_VALUES" ] && helm_args+=(-f "$DETECTED_VALUES")

    deploy_out=$(helm "${helm_args[@]}" 2>&1) || {
        add_step "helm.deploy.${iteration}" "failed" "$deploy_out"
        publish_event "helm.deploy" "failed" "$deploy_out"
        log "Helm deploy failed — letting claude fix"
    }
    add_step "helm.deploy.${iteration}" "success"
    publish_event "helm.deploy" "success"

    # 6b. helm test
    write_state "running" "helm.test" "$iteration"
    publish_event "helm.test" "started"

    test_out=$(helm test app --namespace "$K8S_NAMESPACE" --logs 2>&1) || true
    test_exit=$?

    # Grab pod logs for richer context
    pod_logs=$(kubectl logs -n "$K8S_NAMESPACE" \
        -l "app.kubernetes.io/name=app" \
        --tail=100 --prefix 2>/dev/null || echo "")

    publish_event "helm.test" "$([ $test_exit -eq 0 ] && echo success || echo failed)" "$test_out"

    if [ $test_exit -eq 0 ]; then
        test_passed=true
        add_step "helm.test.${iteration}" "success"
        log "Tests PASSED on iteration $iteration"
        break
    fi

    add_step "helm.test.${iteration}" "failed" "$test_out"
    log "Tests FAILED on iteration $iteration — asking claude to fix"

    # 6c. Claude fix
    write_state "running" "claude.fix" "$iteration"
    publish_event "claude.fix" "started"

    FIX_PROMPT=$(cat <<PROMPT
You are fixing a failing helm test. Task:
<task>
${TASK_DESCRIPTION}
</task>

helm test output (iteration ${iteration}):
<test_output>
${test_out}
</test_output>

Pod logs:
<pod_logs>
${pod_logs}
</pod_logs>

Repository: ${REPO_DIR}
K8s namespace: ${K8S_NAMESPACE}
Tests run as a pod inside the cluster — service URL: http://app.${K8S_NAMESPACE}.svc.cluster.local

Please:
1. Diagnose the root cause
2. Fix the code (not the test spec unless the test is genuinely wrong)
3. Make the minimal change needed to pass
4. Summarize what you changed and why

Iteration ${iteration} of ${MAX_RETRIES}.
PROMPT
)

    fix_response=$(claude_run "$FIX_PROMPT")
    add_step "claude.fix.${iteration}" "success"
    publish_event "claude.fix" "success"
    log "Fix: $(echo "$fix_response" | head -2)"

    # Rebuild image after fix
    if [ -f "$REPO_DIR/Dockerfile" ]; then
        SHA=$(cd "$REPO_DIR" && git rev-parse --short HEAD 2>/dev/null || date +%s)
        IMAGE_TAG="${IMAGE_REGISTRY}/${K8S_NAMESPACE}/app:${AGENT_ID}-fix${iteration}-${SHA}"
        docker build -t "$IMAGE_TAG" "$REPO_DIR" 2>/dev/null && \
            docker push "$IMAGE_TAG" 2>/dev/null || true
        IMAGE_REPO=$(echo "$IMAGE_TAG" | cut -d: -f1)
        IMAGE_VER=$(echo "$IMAGE_TAG" | cut -d: -f2)
    fi
done

if ! $test_passed; then
    fail "tests" "All $MAX_RETRIES iterations exhausted without passing tests"
fi

# ── 7. Tear down namespace ────────────────────────────────────────────────────
kubectl delete namespace "$K8S_NAMESPACE" --wait=false 2>/dev/null || true
add_step "k8s.teardown" "success"
log "Namespace teardown initiated"

# ── 8. Commit + push ──────────────────────────────────────────────────────────
write_state "running" "git.commit"
publish_event "git.commit" "started"

cd "$REPO_DIR"
git add -A
if git diff --cached --quiet; then
    log "Nothing to commit"
    add_step "git.commit" "skipped"
else
    git commit -m "agent(${AGENT_ID}): ${TASK_DESCRIPTION:0:72}

Task-ID: ${TASK_ID}
Iterations: ${iteration}
Co-authored-by: Clutter Agent <agent@clutter.local>"

    PUSH_URL="$REPO_URL"
    [ -n "$GIT_TOKEN" ] && PUSH_URL=$(echo "$REPO_URL" | sed "s|https://|https://${GIT_TOKEN}@|")
    git push "$PUSH_URL" "$GIT_BRANCH" --force-with-lease 2>&1 || log "WARNING: push failed"
    add_step "git.commit" "success"
fi
publish_event "git.commit" "success"

# ── 9. Create PR ──────────────────────────────────────────────────────────────
write_state "running" "gh.pr"
publish_event "gh.pr" "started"

PR_URL=""
if command -v gh &>/dev/null && [ -n "$(git remote get-url origin 2>/dev/null)" ]; then
    PR_BODY=$(cat <<PRBODY
## Summary

${TASK_DESCRIPTION}

**Agent:** ${AGENT_ID}
**Task ID:** ${TASK_ID}
**Test iterations:** ${iteration}

## Test results

All helm tests passing after ${iteration} iteration(s).

*Created automatically by [Clutter](https://github.com/markkovari/clutter)*
PRBODY
)
    PR_URL=$(gh pr create \
        --head "$GIT_BRANCH" \
        --base "main" \
        --title "agent(${AGENT_ID}): ${TASK_DESCRIPTION:0:72}" \
        --body "$PR_BODY" 2>/dev/null || echo "")
    [ -n "$PR_URL" ] && log "PR: $PR_URL" || log "PR skipped"
fi

add_step "gh.pr" "$([ -n "$PR_URL" ] && echo success || echo skipped)"
publish_event "gh.pr" "$([ -n "$PR_URL" ] && echo success || echo skipped)"

if [ -n "$PR_URL" ] && [ -n "$CONTROL_PLANE_URL" ]; then
    curl -sf -X PATCH "$CONTROL_PLANE_URL/api/tasks/$TASK_ID" \
        -H "Content-Type: application/json" \
        -d "{\"pr_url\": \"$PR_URL\", \"branch_name\": \"$GIT_BRANCH\"}" 2>/dev/null || true
fi

# ── 10. Done ──────────────────────────────────────────────────────────────────
write_state "done"
publish_event "pipeline" "success"
stream_conversation "system" "Task complete. PR: ${PR_URL:-none}. Iterations: ${iteration}."
log "Done. PR: ${PR_URL:-none}  Iterations: ${iteration}"
