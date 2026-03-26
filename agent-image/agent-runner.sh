#!/usr/bin/env bash
# Clutter agent runner — Phase 3/4
# Runs the full autonomous loop:
#   clone → helm deploy → test → (claude fixes → redeploy → retest)* → pr
#
# Required env:
#   REPO_URL            — git repo to clone
#   TASK_DESCRIPTION    — what the agent should do
#   ANTHROPIC_API_KEY   — for claude CLI
#
# Optional env:
#   AGENT_ID            — default: agent-1
#   TASK_ID             — default: task-<epoch>
#   NATS_URL            — for event streaming
#   GIT_BRANCH          — branch to commit to (default: agent-{id}/task-{slug})
#   MAX_RETRIES         — max fix iterations (default: 5)
#   APPROVAL_MODE       — none|on-pr|always (default: none)
#   K8S_NAMESPACE       — pre-provisioned namespace (default: clutter-agent-{id})
#   HELM_CHART          — path or name of helm chart (default: /charts/clutter-app)
#   HELM_VALUES         — values file path
#   CONTROL_PLANE_URL   — for streaming conversation back (default: http://clutter-cp:8080)
#   GIT_TOKEN           — GitHub token for push + PR

set -euo pipefail

WORKSPACE="/workspace"
REPO_DIR="$WORKSPACE/repo"
STATE_FILE="$WORKSPACE/state.json"
CONV_LOG="$WORKSPACE/conversation.jsonl"

AGENT_ID="${AGENT_ID:-agent-1}"
TASK_ID="${TASK_ID:-task-$(date +%s)}"
NATS_URL="${NATS_URL:-}"
MAX_RETRIES="${MAX_RETRIES:-5}"
APPROVAL_MODE="${APPROVAL_MODE:-none}"
K8S_NAMESPACE="${K8S_NAMESPACE:-clutter-agent-${AGENT_ID}}"
HELM_CHART="${HELM_CHART:-/charts/clutter-app}"
HELM_VALUES="${HELM_VALUES:-}"
CONTROL_PLANE_URL="${CONTROL_PLANE_URL:-http://clutter-cp:8080}"
GIT_TOKEN="${GIT_TOKEN:-}"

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
    # POST a conversation turn to the control plane for dashboard streaming
    local role="$1" content="$2"
    [ -z "$CONTROL_PLANE_URL" ] && return 0
    local now; now=$(date -u +"%Y-%m-%dT%H:%M:%SZ")
    local payload
    payload=$(printf '{"agent_id":"%s","task_id":"%s","role":"%s","content":%s,"timestamp":"%s"}' \
        "$AGENT_ID" "$TASK_ID" "$role" \
        "$(printf '%s' "$content" | python3 -c 'import json,sys; print(json.dumps(sys.stdin.read()))')" \
        "$now")
    echo "$payload" >> "$CONV_LOG"
    curl -sf -X POST "$CONTROL_PLANE_URL/api/conversation" \
        -H "Content-Type: application/json" \
        -d "$payload" 2>/dev/null || true
    # Also publish to NATS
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

# ── CLAUDE invocation ─────────────────────────────────────────────────────────
# Runs claude --print with a prompt, returns stdout, appends to conv log.

claude_run() {
    local prompt="$1"
    stream_conversation "user" "$prompt"

    local response
    response=$(claude --print \
        --allowedTools "Bash,Read,Write,Edit,Glob,Grep" \
        --max-turns 20 \
        "$prompt" 2>&1) || true

    stream_conversation "assistant" "$response"
    echo "$response"
}

# ── Main ──────────────────────────────────────────────────────────────────────

mkdir -p "$WORKSPACE"
write_state "starting"
log "Agent $AGENT_ID starting task: ${TASK_DESCRIPTION:-<no description>}"

# ── 1. Clone ──────────────────────────────────────────────────────────────────
write_state "cloning" "clone"
publish_event "clone" "started"
t0=$(date +%s)

if [ -n "$GIT_TOKEN" ]; then
    # Rewrite URL to include token for HTTPS auth
    CLONE_URL=$(echo "$REPO_URL" | sed "s|https://|https://${GIT_TOKEN}@|")
else
    CLONE_URL="$REPO_URL"
fi

clone_out=$(git clone --depth 50 "$CLONE_URL" "$REPO_DIR" 2>&1) \
    || fail "clone" "$clone_out"

add_step "clone" "success" "" "$(($(date +%s) - t0))"
publish_event "clone" "success"
log "Cloned $REPO_URL"

# Checkout or create branch
cd "$REPO_DIR"
git checkout -b "$GIT_BRANCH" 2>/dev/null || git checkout "$GIT_BRANCH" 2>/dev/null || true
cd "$WORKSPACE"

# ── 2. Query knowledge layer ──────────────────────────────────────────────────
publish_event "knowledge.query" "started"
knowledge_context=""
if [ -n "$CONTROL_PLANE_URL" ]; then
    knowledge_context=$(curl -sf \
        "$CONTROL_PLANE_URL/api/knowledge/search?q=$(python3 -c "import urllib.parse,sys; print(urllib.parse.quote(sys.argv[1]))" "$TASK_DESCRIPTION")&limit=5" \
        2>/dev/null || echo "[]")
    log "Knowledge context retrieved"
fi
add_step "knowledge.query" "success"
publish_event "knowledge.query" "success"

# ── 3. Build Docker image for the app ─────────────────────────────────────────
write_state "running" "docker.build"
publish_event "docker.build" "started"
t0=$(date +%s)

IMAGE_TAG="${AGENT_ID}-$(cd "$REPO_DIR" && git rev-parse --short HEAD)"
IMAGE_NAME="${K8S_NAMESPACE}/app:${IMAGE_TAG}"

if [ -f "$REPO_DIR/Dockerfile" ]; then
    build_out=$(docker build -t "$IMAGE_NAME" "$REPO_DIR" 2>&1) \
        || fail "docker.build" "$build_out"
    add_step "docker.build" "success" "" "$(($(date +%s) - t0))"
    publish_event "docker.build" "success"
    log "Docker image built: $IMAGE_NAME"
else
    # No Dockerfile — use a pre-built base image or build inside helm test pod
    IMAGE_NAME="node:22-alpine"
    add_step "docker.build" "skipped"
    log "No Dockerfile found, using base image $IMAGE_NAME"
fi

# ── 4. Feedback loop ──────────────────────────────────────────────────────────

iteration=0
test_passed=false

while [ "$iteration" -lt "$MAX_RETRIES" ]; do
    iteration=$((iteration + 1))
    log "=== Iteration $iteration / $MAX_RETRIES ==="
    write_state "running" "helm.deploy" "$iteration"
    publish_event "iteration.${iteration}" "started"

    # 4a. Helm deploy
    helm_args=("upgrade" "--install" "app" "$HELM_CHART"
        "--namespace" "$K8S_NAMESPACE"
        "--wait" "--timeout" "5m"
        "--set" "app.image.repository=$(echo "$IMAGE_NAME" | cut -d: -f1)"
        "--set" "app.image.tag=$(echo "$IMAGE_NAME" | cut -d: -f2)"
    )
    [ -n "$HELM_VALUES" ] && helm_args+=("-f" "$HELM_VALUES")

    deploy_out=$(helm "${helm_args[@]}" 2>&1) || {
        add_step "helm.deploy.${iteration}" "failed" "$deploy_out"
        log "Helm deploy failed (iteration $iteration)"
        # Let claude fix it
    }

    add_step "helm.deploy.${iteration}" "success"
    publish_event "helm.deploy" "success"

    # 4b. Run helm tests
    write_state "running" "helm.test" "$iteration"
    publish_event "helm.test" "started"

    test_out=$(helm test app --namespace "$K8S_NAMESPACE" --logs 2>&1) || true
    test_exit=$?

    # Gather pod logs for richer feedback
    pod_logs=$(kubectl logs -n "$K8S_NAMESPACE" -l "app.kubernetes.io/name=app" \
        --tail=100 --prefix 2>/dev/null || echo "")

    publish_event "helm.test" "$([ $test_exit -eq 0 ] && echo success || echo failed)" "$test_out"

    if [ $test_exit -eq 0 ]; then
        test_passed=true
        add_step "helm.test.${iteration}" "success" "" ""
        log "Tests PASSED on iteration $iteration"
        break
    fi

    add_step "helm.test.${iteration}" "failed" "$test_out"
    log "Tests FAILED on iteration $iteration — invoking claude to fix"

    # 4c. Ask claude to fix the code
    write_state "running" "claude.fix" "$iteration"
    publish_event "claude.fix" "started"

    PROMPT=$(cat <<PROMPT
You are an autonomous software agent working on this task:
<task>
${TASK_DESCRIPTION}
</task>

Previous knowledge from shared memory:
<knowledge>
${knowledge_context}
</knowledge>

The test run for iteration ${iteration} FAILED. Here is the output:
<test_output>
${test_out}
</test_output>

Pod logs:
<pod_logs>
${pod_logs}
</pod_logs>

The repository is at: ${REPO_DIR}

Please:
1. Diagnose the root cause from the test output
2. Fix the code in ${REPO_DIR}
3. Do NOT modify Dockerfile, helm chart, or CI config
4. Make the minimal change to make the tests pass
5. After making changes, respond with a brief summary of what you changed and why

This is iteration ${iteration} of ${MAX_RETRIES}. Be precise.
PROMPT
)

    fix_response=$(claude_run "$PROMPT")
    add_step "claude.fix.${iteration}" "success"
    publish_event "claude.fix" "success"
    log "Claude fix response: $(echo "$fix_response" | head -3)..."

    # Rebuild Docker image after fix
    if [ -f "$REPO_DIR/Dockerfile" ]; then
        IMAGE_TAG="${AGENT_ID}-fix${iteration}-$(cd "$REPO_DIR" && git rev-parse --short HEAD 2>/dev/null || date +%s)"
        IMAGE_NAME="${K8S_NAMESPACE}/app:${IMAGE_TAG}"
        docker build -t "$IMAGE_NAME" "$REPO_DIR" 2>/dev/null || true
    fi
done

if ! $test_passed; then
    fail "tests" "All $MAX_RETRIES iterations exhausted without passing tests"
fi

# ── 5. Commit + push ──────────────────────────────────────────────────────────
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
    push_url="$REPO_URL"
    [ -n "$GIT_TOKEN" ] && push_url=$(echo "$REPO_URL" | sed "s|https://|https://${GIT_TOKEN}@|")
    git push "$push_url" "$GIT_BRANCH" --force-with-lease 2>&1 | tee /tmp/push.log || \
        log "WARNING: push failed: $(cat /tmp/push.log)"
    add_step "git.commit" "success"
fi
publish_event "git.commit" "success"
cd "$WORKSPACE"

# ── 6. Create PR via gh ───────────────────────────────────────────────────────
write_state "running" "gh.pr"
publish_event "gh.pr" "started"

PR_BODY=$(cat <<PRBODY
## Summary

Task: ${TASK_DESCRIPTION}

Agent: ${AGENT_ID}
Task ID: ${TASK_ID}
Iterations to pass: ${iteration}

## Test results

All tests passing after ${iteration} iteration(s).

*Created automatically by [Clutter](https://github.com/markkovari/clutter)*
PRBODY
)

PR_URL=""
if command -v gh &>/dev/null && [ -n "$(git remote get-url origin 2>/dev/null)" ]; then
    PR_URL=$(cd "$REPO_DIR" && gh pr create \
        --head "$GIT_BRANCH" \
        --base "main" \
        --title "agent(${AGENT_ID}): ${TASK_DESCRIPTION:0:72}" \
        --body "$PR_BODY" 2>/dev/null || echo "")
    [ -n "$PR_URL" ] && log "PR created: $PR_URL" || log "PR creation skipped (no remote or gh error)"
fi

add_step "gh.pr" "$([ -n "$PR_URL" ] && echo success || echo skipped)"
publish_event "gh.pr" "$([ -n "$PR_URL" ] && echo success || echo skipped)"

# Report PR URL back to control plane
if [ -n "$PR_URL" ] && [ -n "$CONTROL_PLANE_URL" ]; then
    curl -sf -X PATCH "$CONTROL_PLANE_URL/api/tasks/$TASK_ID" \
        -H "Content-Type: application/json" \
        -d "{\"pr_url\": \"$PR_URL\", \"branch_name\": \"$GIT_BRANCH\"}" 2>/dev/null || true
fi

# ── 7. Done ───────────────────────────────────────────────────────────────────
write_state "done"
publish_event "pipeline" "success"
stream_conversation "system" "Task complete. PR: ${PR_URL:-none}. Iterations: ${iteration}."
log "Agent $AGENT_ID completed task $TASK_ID in $iteration iteration(s). PR: ${PR_URL:-none}"
