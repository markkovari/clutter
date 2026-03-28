# MCP Server

Clutter exposes its API as an MCP (Model Context Protocol) server, so you can manage agents, tasks, and knowledge directly from any Claude session.

## Setup

### Build

```bash
cargo build --release --bin clutter-mcp
```

### Add to Claude Code

Add to `~/.claude/settings.json`:

```json
{
  "mcpServers": {
    "clutter": {
      "command": "/path/to/clutter-mcp",
      "args": ["--url", "http://localhost:3001"]
    }
  }
}
```

Or with environment variable:

```json
{
  "mcpServers": {
    "clutter": {
      "command": "/path/to/clutter-mcp",
      "env": {
        "CLUTTER_URL": "http://localhost:3001"
      }
    }
  }
}
```

### Add to Claude Desktop

Add to `~/Library/Application Support/Claude/claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "clutter": {
      "command": "/path/to/clutter-mcp",
      "args": ["--url", "http://localhost:3001"]
    }
  }
}
```

## Available Tools

| Tool | Description |
|------|-------------|
| `create_task` | Create a task in a project — agents pick it up automatically |
| `list_tasks` | List tasks (filter by project or status) |
| `list_projects` | List all projects |
| `create_project` | Create a new project for a repo |
| `search_knowledge` | Search agent knowledge (semantic + keyword) |
| `get_cluster_status` | Nodes, capacity, running agents, schedulable slots |
| `get_project_stats` | Task counts + knowledge count for a project |
| `requeue_task` | Re-run a failed/completed task |
| `kill_agent` | Stop a running agent |
| `delete_task` | Remove a task from the queue |

## Available Resources

| URI | Description |
|-----|-------------|
| `clutter://projects` | All projects (JSON) |
| `clutter://tasks` | Full task queue (JSON) |
| `clutter://cluster` | Cluster status (JSON) |

## Example Usage

From any Claude session:

> "Create a task in the clutter project to add input validation to the API endpoints"

> "What tasks are currently running?"

> "Search the knowledge base for authentication patterns"

> "How many agent slots are available in the cluster?"

## Requirements

The control-plane must be running (`clutter-control-plane serve --port 3001`) for the MCP server to function. The MCP server is a thin proxy — it translates MCP protocol (JSON-RPC over stdio) to HTTP calls against the control-plane API.
