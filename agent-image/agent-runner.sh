#!/usr/bin/env bash
# Agent runner: clones repo, parses orchestration.toml, executes pipeline, writes state.json.
# Expects REPO_URL environment variable.

set -euo pipefail

WORKSPACE="/workspace"
STATE_FILE="$WORKSPACE/state.json"
TOML_FILE=""

# --- State helpers ---

write_state() {
    local status="$1"
    local current_step="${2:-null}"
    local waiting_for="${3:-null}"

    local steps_json
    steps_json=$(printf '%s' "${STEPS_JSON:-[]}")

    local now
    now=$(date -u +"%Y-%m-%dT%H:%M:%SZ")

    if [ "$current_step" = "null" ]; then
        current_step_field="null"
    else
        current_step_field="\"$current_step\""
    fi

    if [ "$waiting_for" = "null" ]; then
        waiting_for_field="null"
    else
        waiting_for_field="\"$waiting_for\""
    fi

    cat > "$STATE_FILE" <<EOF
{
  "status": "$status",
  "current_step": $current_step_field,
  "steps": $steps_json,
  "waiting_for": $waiting_for_field,
  "started_at": "${STARTED_AT:-$now}",
  "finished_at": $([ "$status" = "done" ] || [ "$status" = "failed" ] && echo "\"$now\"" || echo "null")
}
EOF
}

add_step() {
    local name="$1"
    local status="$2"
    local error="${3:-}"
    local duration="${4:-}"

    local error_field=""
    if [ -n "$error" ]; then
        # Escape quotes and newlines in error message
        error=$(printf '%s' "$error" | head -c 500 | tr '\n' ' ' | sed 's/"/\\"/g')
        error_field=", \"error\": \"$error\""
    fi

    local duration_field=""
    if [ -n "$duration" ]; then
        duration_field=", \"duration_secs\": $duration"
    fi

    local step_json="{\"name\": \"$name\", \"status\": \"$status\"$error_field$duration_field}"

    if [ "$STEPS_JSON" = "[]" ]; then
        STEPS_JSON="[$step_json]"
    else
        # Remove trailing ] and append
        STEPS_JSON="${STEPS_JSON%]},$step_json]"
    fi
}

# --- TOML parser (minimal, handles our schema) ---

# Parse a value from orchestration.toml: get_toml_value <section> <key>
# Supports [services.<name>] and [tests.<name>] sections
get_toml_value() {
    local section="$1"
    local key="$2"
    local in_section=0

    while IFS= read -r line; do
        # Strip comments and trim
        line="${line%%#*}"
        line="$(echo "$line" | sed 's/^[[:space:]]*//;s/[[:space:]]*$//')"

        # Section header
        if [[ "$line" =~ ^\[(.+)\]$ ]]; then
            local current_section="${BASH_REMATCH[1]}"
            if [ "$current_section" = "$section" ]; then
                in_section=1
            else
                in_section=0
            fi
            continue
        fi

        if [ "$in_section" -eq 1 ] && [[ "$line" =~ ^${key}[[:space:]]*=[[:space:]]*\"(.*)\"$ ]]; then
            echo "${BASH_REMATCH[1]}"
            return 0
        fi
    done < "$TOML_FILE"
    return 1
}

# List all sections matching a prefix (e.g., "services." returns "services.backend services.frontend")
list_sections() {
    local prefix="$1"
    grep -oP "^\[${prefix}[^]]+\]" "$TOML_FILE" | sed 's/^\[//;s/\]$//' | sort -u
}

# --- Run a command and capture result ---

run_step() {
    local step_name="$1"
    local command="$2"
    local working_dir="${3:-.}"

    write_state "running" "$step_name"

    local start_time
    start_time=$(date +%s)

    local output
    local exit_code=0

    cd "$WORKSPACE/$working_dir"
    output=$(eval "$command" 2>&1) || exit_code=$?
    cd "$WORKSPACE"

    local end_time
    end_time=$(date +%s)
    local duration=$((end_time - start_time))

    if [ "$exit_code" -eq 0 ]; then
        add_step "$step_name" "success" "" "$duration"
    else
        add_step "$step_name" "failed" "$output" "$duration"
        write_state "failed" "$step_name"
        exit 1
    fi
}

# --- Main ---

STEPS_JSON="[]"
STARTED_AT=$(date -u +"%Y-%m-%dT%H:%M:%SZ")

mkdir -p "$WORKSPACE"

# Phase: starting
write_state "starting"

# Phase: cloning
if [ -z "${REPO_URL:-}" ]; then
    add_step "clone" "failed" "REPO_URL environment variable not set"
    write_state "failed" "clone"
    exit 1
fi

write_state "cloning" "clone"
clone_start=$(date +%s)
clone_output=$(git clone --depth 1 "$REPO_URL" "$WORKSPACE/repo" 2>&1) || {
    clone_end=$(date +%s)
    add_step "clone" "failed" "$clone_output" "$((clone_end - clone_start))"
    write_state "failed" "clone"
    exit 1
}
clone_end=$(date +%s)
add_step "clone" "success" "" "$((clone_end - clone_start))"

# Find orchestration.toml
if [ -f "$WORKSPACE/repo/orchestration.toml" ]; then
    TOML_FILE="$WORKSPACE/repo/orchestration.toml"
else
    add_step "config" "failed" "orchestration.toml not found in repo root"
    write_state "failed" "config"
    exit 1
fi
add_step "config" "success"

# Phase: running
write_state "running"

# Execute service steps: install, build, run (in definition order)
for phase in install build run; do
    for section in $(list_sections "services."); do
        service_name="${section#services.}"
        cmd=$(get_toml_value "$section" "$phase" || true)
        if [ -n "$cmd" ]; then
            working_dir=$(get_toml_value "$section" "working_dir" || echo "repo")
            # Prepend "repo/" if working_dir is relative and not already prefixed
            if [[ "$working_dir" != /* ]] && [[ "$working_dir" != repo/* ]] && [[ "$working_dir" != "repo" ]]; then
                working_dir="repo/$working_dir"
            fi
            run_step "${service_name}.${phase}" "$cmd" "$working_dir"
        fi
    done
done

# Execute tests
for section in $(list_sections "tests."); do
    test_name="${section#tests.}"
    cmd=$(get_toml_value "$section" "command" || true)
    if [ -z "$cmd" ]; then
        # Legacy format: [tests] with key = "command"
        cmd=$(get_toml_value "tests" "$test_name" || true)
    fi
    if [ -n "$cmd" ]; then
        working_dir=$(get_toml_value "$section" "working_dir" || echo "repo")
        if [[ "$working_dir" != /* ]] && [[ "$working_dir" != repo/* ]] && [[ "$working_dir" != "repo" ]]; then
            working_dir="repo/$working_dir"
        fi
        run_step "test.${test_name}" "$cmd" "$working_dir"
    fi
done

# Done
write_state "done"
echo "Agent completed successfully."
