#!/usr/bin/env bash
# Clutter agent runner — clone → claude implement → K8s/Helm test loop → PR
#
# Auth (all via host mounts, no secrets baked in):
#   ~/.claude        — Claude Code session
#   ~/.config/gh     — GitHub CLI session (gh auth git-credential)
#   ~/.kube/config   — K8s cluster (optional)
#
# Required env:
#   REPO_URL            — git repo to clone
#   TASK_DESCRIPTION    — what the agent should do
#
# Optional env:
#   AGENT_ID            — default: agent-1
#   TASK_ID             — default: task-<epoch>
#   NATS_URL            — for event streaming
#   GIT_BRANCH          — branch name override
#   MAX_RETRIES         — max fix iterations (default: 5)
#   CONTROL_PLANE_URL   — stream conversation + logs back
#   HELM_CHART          — chart path (default: /charts/clutter-app)
#   HELM_VALUES         — values file inside repo (optional)
#   K8S_NAMESPACE       — override namespace
#   IMAGE_REGISTRY      — image registry prefix (default: registry.internal)

set -euo pipefail

WORKSPACE="/workspace"
REPO_DIR="$WORKSPACE/repo"
STATE_FILE="$WORKSPACE/state.json"
CONV_LOG="$WORKSPACE/conversation.jsonl"
LOG_FILE="$WORKSPACE/agent.log"

AGENT_ID="${AGENT_ID:-agent-1}"
TASK_ID="${TASK_ID:-task-$(date +%s)}"
NATS_URL="${NATS_URL:-}"
MAX_RETRIES="${MAX_RETRIES:-5}"
CONTROL_PLANE_URL="${CONTROL_PLANE_URL:-}"
HELM_CHART="${HELM_CHART:-/charts/clutter-app}"
HELM_VALUES="${HELM_VALUES:-}"
K8S_NAMESPACE="${K8S_NAMESPACE:-clutter-agent-${AGENT_ID}}"
IMAGE_REGISTRY="${IMAGE_REGISTRY:-registry.internal}"

SLUG=$(echo "${TASK_DESCRIPTION:-task}" | tr '[:upper:]' '[:lower:]' | tr -cs 'a-z0-9' '-' | cut -c1-40 | sed 's/-$//')
GIT_BRANCH="${GIT_BRANCH:-${AGENT_ID}/${SLUG}}"

STARTED_AT=$(date -u +"%Y-%m-%dT%H:%M:%SZ")
STEPS_JSON="[]"
LOG_LINES="[]"

# ── Helpers ───────────────────────────────────────────────────────────────────

log() {
    local msg="[$(date -u +%H:%M:%S)] $*"
    echo "$msg" | tee -a "$LOG_FILE"
    # Append to LOG_LINES JSON array (keep last 200 lines)
    local escaped
    escaped=$(printf '%s' "$msg" | sed 's/\\/\\\\/g; s/"/\\"/g')
    if [ "$LOG_LINES" = "[]" ]; then
        LOG_LINES='["'"$escaped"'"]'
    else
        LOG_LINES="${LOG_LINES%]}"',"'"$escaped"'"]'
    fi
    # Flush log to state file
    update_logs
    # Stream to NATS for real-time dashboard
    stream_log_line "$msg"
}

update_logs() {
    [ -f "$STATE_FILE" ] || return 0
    # Replace the logs field in state.json using python3 (always available)
    python3 - "$STATE_FILE" "$LOG_LINES" <<'PYEOF'
import sys, json
path, logs_raw = sys.argv[1], sys.argv[2]
try:
    with open(path) as f:
        state = json.load(f)
    state["logs"] = json.loads(logs_raw)
    with open(path, "w") as f:
        json.dump(state, f)
except Exception:
    pass
PYEOF
}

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

# Buffer for NATS log streaming — flush after N lines or on explicit call
NATS_LOG_BUFFER=""
NATS_LOG_COUNT=0

stream_logs_flush() {
    [ -z "$NATS_URL" ] && return 0
    [ -z "$NATS_LOG_BUFFER" ] && return 0
    local payload
    payload=$(printf '{"agent_id":"%s","task_id":"%s","lines":[%s]}' \
        "$AGENT_ID" "$TASK_ID" "$NATS_LOG_BUFFER")
    nats pub "agent.${AGENT_ID}.logs" "$payload" --server "$NATS_URL" 2>/dev/null || true
    NATS_LOG_BUFFER=""
    NATS_LOG_COUNT=0
}

stream_log_line() {
    [ -z "$NATS_URL" ] && return 0
    local escaped
    escaped=$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')
    if [ -z "$NATS_LOG_BUFFER" ]; then
        NATS_LOG_BUFFER="\"$escaped\""
    else
        NATS_LOG_BUFFER="$NATS_LOG_BUFFER,\"$escaped\""
    fi
    NATS_LOG_COUNT=$((NATS_LOG_COUNT + 1))
    # Flush every 5 lines
    [ "$NATS_LOG_COUNT" -ge 5 ] && stream_logs_flush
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
    local step_json="null"
    [ "$current_step" != "null" ] && step_json="\"$current_step\""
    local finished="null"
    if [ "$status" = "done" ] || [ "$status" = "failed" ]; then
        finished="\"$(date -u +%Y-%m-%dT%H:%M:%SZ)\""
    fi
    printf '{\n  "status": "%s",\n  "current_step": %s,\n  "steps": %s,\n  "logs": %s,\n  "waiting_for": null,\n  "iteration": %s,\n  "started_at": "%s",\n  "finished_at": %s\n}\n' \
        "$status" "$step_json" "$STEPS_JSON" "$LOG_LINES" "$iteration" "$STARTED_AT" "$finished" > "$STATE_FILE"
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

has_kubectl() { command -v kubectl &>/dev/null && kubectl version --client &>/dev/null 2>&1; }
has_helm()    { command -v helm &>/dev/null; }

claude_run() {
    local prompt="$1"
    stream_conversation "user" "$prompt"

    # Capture full text output while streaming JSON events to NATS in real-time.
    # --bare             : skip hooks, keychain reads, CLAUDE.md discovery — clean sandbox
    # --dangerously-skip-permissions : no interactive prompts in container
    # --output-format stream-json : emits one JSON object per line so we can relay turns live
    local tmp_response; tmp_response=$(mktemp)
    local full_text=""

    claude --print \
        --bare \
        --dangerously-skip-permissions \
        --allowedTools "Bash,Read,Write,Edit,Glob,Grep" \
        --max-turns 30 \
        --output-format stream-json \
        "$prompt" 2>&1 | while IFS= read -r line; do
            # Each line is a JSON event; extract text content for the final summary
            # and relay assistant messages to NATS immediately.
            msg_type=$(echo "$line" | python3 -c "
import sys, json
try:
    d = json.loads(sys.stdin.read())
    print(d.get('type',''))
except: print('')
" 2>/dev/null)

            if [ "$msg_type" = "assistant" ]; then
                content=$(echo "$line" | python3 -c "
import sys, json
try:
    d = json.loads(sys.stdin.read())
    blocks = d.get('message', {}).get('content', [])
    texts = [b.get('text','') for b in blocks if b.get('type')=='text']
    print('\n'.join(texts))
except: pass
" 2>/dev/null)
                [ -n "$content" ] && echo "$content" >> "$tmp_response"
                [ -n "$NATS_URL" ] && stream_conversation "assistant" "$content"
            fi
        done || true

    full_text=$(cat "$tmp_response" 2>/dev/null || echo "")
    rm -f "$tmp_response"

    # If streaming produced nothing (e.g. --bare + keychain issue), fall back to plain mode.
    if [ -z "$full_text" ]; then
        full_text=$(claude --print \
            --dangerously-skip-permissions \
            --allowedTools "Bash,Read,Write,Edit,Glob,Grep" \
            --max-turns 30 \
            "$prompt" 2>&1) || true
        stream_conversation "assistant" "$full_text"
    fi

    echo "$full_text"
}

# ── Main ──────────────────────────────────────────────────────────────────────

mkdir -p "$WORKSPACE"
write_state "starting"
log "Agent $AGENT_ID — task: ${TASK_DESCRIPTION:-<no description>}"
log "Repo:  ${REPO_URL:-<none>}"
log "Branch: $GIT_BRANCH"

# ── 0. Heartbeat loop (background) ────────────────────────────────────────────
# Periodically pings the control plane so the watchdog knows this task is alive.
HEARTBEAT_PID=""
if [ -n "$CONTROL_PLANE_URL" ]; then
    (
        while true; do
            sleep 120  # every 2 minutes
            curl -sf -X POST "$CONTROL_PLANE_URL/api/tasks/$TASK_ID/heartbeat" 2>/dev/null || true
        done
    ) &
    HEARTBEAT_PID=$!
    # Ensure heartbeat dies when we exit
    trap 'kill $HEARTBEAT_PID 2>/dev/null || true' EXIT
    log "Heartbeat started, pid=$HEARTBEAT_PID, interval=120s"
fi

# ── 1. Clone ──────────────────────────────────────────────────────────────────
write_state "cloning" "clone"
publish_event "clone" "started"
t0=$(date +%s)

[ -z "${REPO_URL:-}" ] && fail "clone" "REPO_URL is not set"

log "Cloning $REPO_URL ..."
# Git is configured (Dockerfile) to rewrite https://github.com/ → git@github.com:
# so SSH key (mounted from host ~/.ssh) is used automatically — no token needed.
# If GH_TOKEN is set as a fallback (e.g. CI), configure it too.
if [ -n "${GH_TOKEN:-}" ]; then
    export GITHUB_TOKEN="${GH_TOKEN}"
fi
clone_out=$(git clone --depth 50 "$REPO_URL" "$REPO_DIR" 2>&1) \
    || fail "clone" "$clone_out"

add_step "clone" "success" "" "$(($(date +%s) - t0))"
publish_event "clone" "success"
log "Cloned OK"

cd "$REPO_DIR"
git checkout -b "$GIT_BRANCH" 2>/dev/null || git checkout "$GIT_BRANCH" 2>/dev/null || true

# ── 2. K8s namespace (optional — skip if kubectl unavailable) ─────────────────
if has_kubectl; then
    write_state "running" "k8s.provision"
    publish_event "k8s.provision" "started"
    log "Provisioning K8s namespace: $K8S_NAMESPACE"
    kubectl create namespace "$K8S_NAMESPACE" 2>/dev/null || true
    kubectl label namespace "$K8S_NAMESPACE" \
        "clutter/agent-id=$AGENT_ID" "clutter/managed=true" --overwrite 2>/dev/null || true
    add_step "k8s.provision" "success"
    publish_event "k8s.provision" "success"
    log "Namespace ready"
else
    log "kubectl not available — skipping K8s provisioning"
    add_step "k8s.provision" "skipped"
fi

# ── 3. Query knowledge layer ──────────────────────────────────────────────────
knowledge_context="[]"
if [ -n "$CONTROL_PLANE_URL" ]; then
    encoded=$(python3 -c "import urllib.parse,sys; print(urllib.parse.quote(sys.argv[1]))" "$TASK_DESCRIPTION" 2>/dev/null || echo "")
    knowledge_context=$(curl -sf \
        "$CONTROL_PLANE_URL/api/knowledge/search?q=${encoded}&limit=5" \
        2>/dev/null || echo "[]")
fi
add_step "knowledge.query" "success"
publish_event "knowledge.query" "success"
log "Knowledge context fetched"

# ── 4. Claude implements the task ─────────────────────────────────────────────
write_state "running" "claude.implement"
publish_event "claude.implement" "started"
t0=$(date +%s)
log "Starting Claude implementation..."

DETECTED_VALUES=""
if [ -n "$HELM_VALUES" ] && [ -f "$REPO_DIR/$HELM_VALUES" ]; then
    DETECTED_VALUES="$REPO_DIR/$HELM_VALUES"
elif [ -f "$REPO_DIR/helm-values.yaml" ]; then
    DETECTED_VALUES="$REPO_DIR/helm-values.yaml"
elif [ -f "$REPO_DIR/values.yaml" ]; then
    DETECTED_VALUES="$REPO_DIR/values.yaml"
fi

K8S_AVAILABLE=$(has_kubectl && echo "yes" || echo "no")
HELM_AVAILABLE=$(has_helm && echo "yes" || echo "no")

read -r -d '' IMPLEMENT_PROMPT <<'IMPLEMENT_EOF'
You are an autonomous software agent.

Your task:
<task>
__TASK_DESCRIPTION__
</task>

Relevant knowledge from previous tasks:
<knowledge>
__KNOWLEDGE__
</knowledge>

Repository cloned to: __REPO_DIR__
Working branch: __GIT_BRANCH__
K8s available: __K8S__
Helm available: __HELM__

Instructions:
1. Read the existing code and understand what already exists
2. Implement the task -- make real, committed changes
3. Write tests appropriate for this codebase
4. If K8s/Helm are available, write tests that will pass as a helm test pod
5. Do NOT commit -- just make the changes on disk

Reply with a brief summary of what you changed.
IMPLEMENT_EOF
IMPLEMENT_PROMPT="${IMPLEMENT_PROMPT//__TASK_DESCRIPTION__/$TASK_DESCRIPTION}"
IMPLEMENT_PROMPT="${IMPLEMENT_PROMPT//__KNOWLEDGE__/$knowledge_context}"
IMPLEMENT_PROMPT="${IMPLEMENT_PROMPT//__REPO_DIR__/$REPO_DIR}"
IMPLEMENT_PROMPT="${IMPLEMENT_PROMPT//__GIT_BRANCH__/$GIT_BRANCH}"
IMPLEMENT_PROMPT="${IMPLEMENT_PROMPT//__K8S__/$K8S_AVAILABLE}"
IMPLEMENT_PROMPT="${IMPLEMENT_PROMPT//__HELM__/$HELM_AVAILABLE}"

impl_response=$(claude_run "$IMPLEMENT_PROMPT")
add_step "claude.implement" "success" "" "$(($(date +%s) - t0))"
publish_event "claude.implement" "success"
log "Implementation: $(echo "$impl_response" | head -2)"

# ── 5. Build Docker image (if Dockerfile present) ─────────────────────────────
IMAGE_TAG="skip"
if [ -f "$REPO_DIR/Dockerfile" ] && command -v docker &>/dev/null; then
    write_state "running" "docker.build"
    publish_event "docker.build" "started"
    t0=$(date +%s)
    log "Building Docker image..."

    SHA=$(git rev-parse --short HEAD 2>/dev/null || date +%s)
    IMAGE_TAG="${IMAGE_REGISTRY}/${K8S_NAMESPACE}/app:${AGENT_ID}-${SHA}"
    build_out=$(docker build -t "$IMAGE_TAG" "$REPO_DIR" 2>&1) \
        || fail "docker.build" "$build_out"
    docker push "$IMAGE_TAG" 2>&1 || true
    add_step "docker.build" "success" "" "$(($(date +%s) - t0))"
    publish_event "docker.build" "success"
    log "Image built: $IMAGE_TAG"
else
    IMAGE_TAG="node:22-alpine"
    add_step "docker.build" "skipped"
    log "No Dockerfile or Docker unavailable — skipping image build"
fi

IMAGE_REPO=$(echo "$IMAGE_TAG" | cut -d: -f1)
IMAGE_VER=$(echo "$IMAGE_TAG" | cut -d: -f2)

# ── 6. Helm deploy + test loop (only if helm + kubectl available) ──────────────
test_passed=true
iteration=0

if has_helm && has_kubectl; then
    test_passed=false
    while [ "$iteration" -lt "$MAX_RETRIES" ]; do
        iteration=$((iteration + 1))
        log "=== Helm iteration $iteration / $MAX_RETRIES ==="
        write_state "running" "helm.deploy" "$iteration"
        publish_event "iteration.${iteration}" "started"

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
            log "Helm deploy failed"
        }
        add_step "helm.deploy.${iteration}" "success"
        publish_event "helm.deploy" "success"

        write_state "running" "helm.test" "$iteration"
        publish_event "helm.test" "started"
        test_out=$(helm test app --namespace "$K8S_NAMESPACE" --logs 2>&1) || true
        test_exit=$?
        pod_logs=$(kubectl logs -n "$K8S_NAMESPACE" -l "app.kubernetes.io/name=app" --tail=100 --prefix 2>/dev/null || echo "")
        publish_event "helm.test" "$([ $test_exit -eq 0 ] && echo success || echo failed)" "$test_out"

        if [ $test_exit -eq 0 ]; then
            test_passed=true
            add_step "helm.test.${iteration}" "success"
            log "Tests PASSED on iteration $iteration"
            break
        fi

        add_step "helm.test.${iteration}" "failed" "$test_out"
        log "Tests FAILED — asking claude to fix"
        write_state "running" "claude.fix" "$iteration"

        read -r -d '' FIX_PROMPT <<'FIX_EOF'
Fix failing helm tests. Task: __TASK__

helm test output, iteration __ITER__:
__TEST_OUT__

Pod logs:
__POD_LOGS__

Repository: __REPO__
Iteration __ITER__ of __MAX__.

Diagnose and fix -- minimal change to pass. Summarize what you changed.
FIX_EOF
        FIX_PROMPT="${FIX_PROMPT//__TASK__/$TASK_DESCRIPTION}"
        FIX_PROMPT="${FIX_PROMPT//__ITER__/$iteration}"
        FIX_PROMPT="${FIX_PROMPT//__TEST_OUT__/$test_out}"
        FIX_PROMPT="${FIX_PROMPT//__POD_LOGS__/$pod_logs}"
        FIX_PROMPT="${FIX_PROMPT//__REPO__/$REPO_DIR}"
        FIX_PROMPT="${FIX_PROMPT//__MAX__/$MAX_RETRIES}"
        fix_response=$(claude_run "$FIX_PROMPT")
        add_step "claude.fix.${iteration}" "success"
        log "Fix: $(echo "$fix_response" | head -2)"

        if [ -f "$REPO_DIR/Dockerfile" ] && command -v docker &>/dev/null; then
            SHA=$(git rev-parse --short HEAD 2>/dev/null || date +%s)
            IMAGE_TAG="${IMAGE_REGISTRY}/${K8S_NAMESPACE}/app:${AGENT_ID}-fix${iteration}-${SHA}"
            docker build -t "$IMAGE_TAG" "$REPO_DIR" 2>/dev/null && \
                docker push "$IMAGE_TAG" 2>/dev/null || true
            IMAGE_REPO=$(echo "$IMAGE_TAG" | cut -d: -f1)
            IMAGE_VER=$(echo "$IMAGE_TAG" | cut -d: -f2)
        fi
    done

    $test_passed || fail "tests" "All $MAX_RETRIES iterations exhausted without passing tests"

    kubectl delete namespace "$K8S_NAMESPACE" --wait=false 2>/dev/null || true
    add_step "k8s.teardown" "success"
    log "Namespace teardown initiated"
else
    log "Helm/K8s not available — skipping deploy+test loop"
    add_step "helm.test" "skipped"
fi

# ── 7. Commit + push ──────────────────────────────────────────────────────────
write_state "running" "git.commit"
publish_event "git.commit" "started"
log "Committing changes..."

cd "$REPO_DIR"
git add -A
if git diff --cached --quiet; then
    log "Nothing to commit"
    add_step "git.commit" "skipped"
else
    COMMIT_MSG="agent/${AGENT_ID}: ${TASK_DESCRIPTION:0:72}

Task-ID: ${TASK_ID}
Iterations: ${iteration}
Co-authored-by: Clutter Agent <agent@clutter.local>"
    git commit -m "$COMMIT_MSG"

    git push origin "$GIT_BRANCH" --force-with-lease 2>&1 \
        || log "WARNING: push failed -- check gh auth"
    add_step "git.commit" "success"
fi
publish_event "git.commit" "success"

# ── 8. Create PR ──────────────────────────────────────────────────────────────
write_state "running" "gh.pr"
publish_event "gh.pr" "started"
log "Creating PR..."

PR_URL=""
if command -v gh &>/dev/null; then
    PR_BODY="## Summary

${TASK_DESCRIPTION}

**Agent:** ${AGENT_ID}
**Task ID:** ${TASK_ID}
**Iterations:** ${iteration}

*Created automatically by Clutter*"
    PR_URL=$(gh pr create \
        --head "$GIT_BRANCH" \
        --base "main" \
        --title "agent[${AGENT_ID}]: ${TASK_DESCRIPTION:0:72}" \
        --body "$PR_BODY" 2>&1 | grep "https://" || echo "")
    [ -n "$PR_URL" ] && log "PR: $PR_URL" || log "PR skipped -- gh pr create returned no URL"
fi

add_step "gh.pr" "$([ -n "$PR_URL" ] && echo success || echo skipped)"
publish_event "gh.pr" "$([ -n "$PR_URL" ] && echo success || echo skipped)"

if [ -n "$CONTROL_PLANE_URL" ]; then
    curl -sf -X PATCH "$CONTROL_PLANE_URL/api/tasks/$TASK_ID" \
        -H "Content-Type: application/json" \
        -d "{\"pr_url\": $([ -n "$PR_URL" ] && echo "\"$PR_URL\"" || echo "null"), \"branch_name\": \"$GIT_BRANCH\"}" \
        2>/dev/null || true
fi

# ── 9. Write knowledge ────────────────────────────────────────────────────────
if [ -n "$CONTROL_PLANE_URL" ]; then
    knowledge_content="Task '${TASK_DESCRIPTION}' completed by ${AGENT_ID} on branch ${GIT_BRANCH}. Iterations: ${iteration}. PR: ${PR_URL:-none}. Summary: $(echo "$impl_response" | head -5 | tr '\n' ' ')"
    knowledge_tags='["task","success","'"${AGENT_ID}"'"]'
    [ -n "$PR_URL" ] && knowledge_tags='["task","success","pr","'"${AGENT_ID}"'"]'
    curl -sf -X POST "$CONTROL_PLANE_URL/api/knowledge" \
        -H "Content-Type: application/json" \
        -d "{\"content\": $(printf '%s' "$knowledge_content" | python3 -c 'import json,sys; print(json.dumps(sys.stdin.read()))'), \"source\": \"${TASK_ID}\", \"tags\": ${knowledge_tags}}" \
        2>/dev/null || log "WARNING: failed to write knowledge chunk"
    log "Knowledge chunk written"
fi

# Flush any remaining buffered log lines to NATS
stream_logs_flush

# ── 10. Done ──────────────────────────────────────────────────────────────────
log "Done. PR: ${PR_URL:-none}  Iterations: ${iteration}"
write_state "done"
publish_event "pipeline" "success"
stream_conversation "system" "Task complete. PR: ${PR_URL:-none}. Iterations: ${iteration}."
