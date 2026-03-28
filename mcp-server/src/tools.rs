use serde_json::{Value, json};

pub fn list_tools(id: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "tools": [
                {
                    "name": "create_task",
                    "description": "Create a new task in a project. The task will be picked up by an agent automatically.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "project_id": { "type": "string", "description": "Project ID to add the task to" },
                            "description": { "type": "string", "description": "What the agent should do" }
                        },
                        "required": ["project_id", "description"]
                    }
                },
                {
                    "name": "list_tasks",
                    "description": "List all tasks, optionally filtered by project or status.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "project_id": { "type": "string", "description": "Filter by project ID" },
                            "status": { "type": "string", "description": "Filter by status: open, claimed, in_progress, done, failed" }
                        }
                    }
                },
                {
                    "name": "list_projects",
                    "description": "List all projects.",
                    "inputSchema": { "type": "object", "properties": {} }
                },
                {
                    "name": "create_project",
                    "description": "Create a new project to group tasks by repository.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string", "description": "Project name" },
                            "repo_url": { "type": "string", "description": "Git repository URL" },
                            "description": { "type": "string", "description": "Optional project description" }
                        },
                        "required": ["name", "repo_url"]
                    }
                },
                {
                    "name": "search_knowledge",
                    "description": "Search the knowledge base for information from past agent runs. Tries semantic search first, falls back to keyword.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "query": { "type": "string", "description": "Search query" },
                            "limit": { "type": "integer", "description": "Max results (default 5)" }
                        },
                        "required": ["query"]
                    }
                },
                {
                    "name": "get_cluster_status",
                    "description": "Get cluster status: nodes, capacity, running agents, schedulable slots.",
                    "inputSchema": { "type": "object", "properties": {} }
                },
                {
                    "name": "get_project_stats",
                    "description": "Get task counts and knowledge count for a project.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "project_id": { "type": "string", "description": "Project ID" }
                        },
                        "required": ["project_id"]
                    }
                },
                {
                    "name": "requeue_task",
                    "description": "Requeue a failed or completed task so an agent picks it up again.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "task_id": { "type": "string", "description": "Task ID to requeue" }
                        },
                        "required": ["task_id"]
                    }
                },
                {
                    "name": "kill_agent",
                    "description": "Kill a running agent and fail its current task.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "agent_id": { "type": "string", "description": "Agent ID to kill" }
                        },
                        "required": ["agent_id"]
                    }
                },
                {
                    "name": "delete_task",
                    "description": "Delete a task from the queue.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "task_id": { "type": "string", "description": "Task ID to delete" }
                        },
                        "required": ["task_id"]
                    }
                }
            ]
        }
    })
}

pub async fn call_tool(
    id: &Value,
    params: &Value,
    client: &reqwest::Client,
    base_url: &str,
) -> Value {
    let tool_name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));

    let result = match tool_name {
        "create_task" => tool_create_task(&args, client, base_url).await,
        "list_tasks" => tool_list_tasks(&args, client, base_url).await,
        "list_projects" => tool_list_projects(client, base_url).await,
        "create_project" => tool_create_project(&args, client, base_url).await,
        "search_knowledge" => tool_search_knowledge(&args, client, base_url).await,
        "get_cluster_status" => tool_get_cluster(client, base_url).await,
        "get_project_stats" => tool_get_project_stats(&args, client, base_url).await,
        "requeue_task" => tool_requeue_task(&args, client, base_url).await,
        "kill_agent" => tool_kill_agent(&args, client, base_url).await,
        "delete_task" => tool_delete_task(&args, client, base_url).await,
        _ => Err(format!("Unknown tool: {tool_name}")),
    };

    match result {
        Ok(content) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{
                    "type": "text",
                    "text": content
                }]
            }
        }),
        Err(e) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{
                    "type": "text",
                    "text": format!("Error: {e}")
                }],
                "isError": true
            }
        }),
    }
}

// ── Tool implementations ─────────────────────────────────────────────────────

async fn api_get(client: &reqwest::Client, url: &str) -> Result<String, String> {
    client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Request failed: {e}"))?
        .text()
        .await
        .map_err(|e| format!("Read failed: {e}"))
}

async fn api_post(client: &reqwest::Client, url: &str, body: &Value) -> Result<String, String> {
    client
        .post(url)
        .json(body)
        .send()
        .await
        .map_err(|e| format!("Request failed: {e}"))?
        .text()
        .await
        .map_err(|e| format!("Read failed: {e}"))
}

async fn tool_create_task(
    args: &Value,
    client: &reqwest::Client,
    base_url: &str,
) -> Result<String, String> {
    let project_id = args
        .get("project_id")
        .and_then(|v| v.as_str())
        .ok_or("project_id is required")?;
    let description = args
        .get("description")
        .and_then(|v| v.as_str())
        .ok_or("description is required")?;

    let url = format!("{base_url}/api/projects/{project_id}/tasks");
    let body = json!({ "description": description });
    let result = api_post(client, &url, &body).await?;
    Ok(format!("Task created: {result}"))
}

async fn tool_list_tasks(
    args: &Value,
    client: &reqwest::Client,
    base_url: &str,
) -> Result<String, String> {
    let project_id = args.get("project_id").and_then(|v| v.as_str());
    let status_filter = args.get("status").and_then(|v| v.as_str());

    let url = if let Some(pid) = project_id {
        format!("{base_url}/api/projects/{pid}/tasks")
    } else {
        format!("{base_url}/api/tasks")
    };

    let text = api_get(client, &url).await?;

    // Optionally filter by status
    if let Some(status) = status_filter {
        let tasks: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
        let filtered: Vec<&Value> = tasks
            .iter()
            .filter(|t| t.get("status").and_then(|s| s.as_str()) == Some(status))
            .collect();
        Ok(serde_json::to_string_pretty(&filtered).unwrap_or(text))
    } else {
        // Pretty-print for readability
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::String(text.clone()));
        Ok(serde_json::to_string_pretty(&parsed).unwrap_or(text))
    }
}

async fn tool_list_projects(client: &reqwest::Client, base_url: &str) -> Result<String, String> {
    let text = api_get(client, &format!("{base_url}/api/projects")).await?;
    let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::String(text.clone()));
    Ok(serde_json::to_string_pretty(&parsed).unwrap_or(text))
}

async fn tool_create_project(
    args: &Value,
    client: &reqwest::Client,
    base_url: &str,
) -> Result<String, String> {
    let name = args
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or("name is required")?;
    let repo_url = args
        .get("repo_url")
        .and_then(|v| v.as_str())
        .ok_or("repo_url is required")?;
    let description = args.get("description").and_then(|v| v.as_str());

    let mut body = json!({ "name": name, "repo_url": repo_url });
    if let Some(desc) = description {
        body["description"] = json!(desc);
    }

    let result = api_post(client, &format!("{base_url}/api/projects"), &body).await?;
    Ok(format!("Project created: {result}"))
}

async fn tool_search_knowledge(
    args: &Value,
    client: &reqwest::Client,
    base_url: &str,
) -> Result<String, String> {
    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .ok_or("query is required")?;
    let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(5);

    let encoded = urlencoded(query);
    // Try semantic first
    let url = format!("{base_url}/api/knowledge/semantic?q={encoded}&limit={limit}");
    let text = api_get(client, &url).await?;

    let results: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
    if results.is_empty() {
        // Fall back to keyword
        let url = format!("{base_url}/api/knowledge/search?q={encoded}&limit={limit}");
        let text = api_get(client, &url).await?;
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::String(text.clone()));
        Ok(serde_json::to_string_pretty(&parsed).unwrap_or_default())
    } else {
        Ok(serde_json::to_string_pretty(&results).unwrap_or(text))
    }
}

async fn tool_get_cluster(client: &reqwest::Client, base_url: &str) -> Result<String, String> {
    let text = api_get(client, &format!("{base_url}/api/cluster")).await?;
    let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::String(text.clone()));
    Ok(serde_json::to_string_pretty(&parsed).unwrap_or(text))
}

async fn tool_get_project_stats(
    args: &Value,
    client: &reqwest::Client,
    base_url: &str,
) -> Result<String, String> {
    let project_id = args
        .get("project_id")
        .and_then(|v| v.as_str())
        .ok_or("project_id is required")?;
    let text = api_get(
        client,
        &format!("{base_url}/api/projects/{project_id}/stats"),
    )
    .await?;
    let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::String(text.clone()));
    Ok(serde_json::to_string_pretty(&parsed).unwrap_or(text))
}

async fn tool_requeue_task(
    args: &Value,
    client: &reqwest::Client,
    base_url: &str,
) -> Result<String, String> {
    let task_id = args
        .get("task_id")
        .and_then(|v| v.as_str())
        .ok_or("task_id is required")?;
    client
        .post(format!("{base_url}/api/tasks/{task_id}/requeue"))
        .send()
        .await
        .map_err(|e| format!("Request failed: {e}"))?;
    Ok(format!("Task {task_id} requeued"))
}

async fn tool_kill_agent(
    args: &Value,
    client: &reqwest::Client,
    base_url: &str,
) -> Result<String, String> {
    let agent_id = args
        .get("agent_id")
        .and_then(|v| v.as_str())
        .ok_or("agent_id is required")?;
    let text = client
        .post(format!("{base_url}/api/agents/{agent_id}/kill"))
        .send()
        .await
        .map_err(|e| format!("Request failed: {e}"))?
        .text()
        .await
        .map_err(|e| format!("Read failed: {e}"))?;
    Ok(format!("Agent killed: {text}"))
}

async fn tool_delete_task(
    args: &Value,
    client: &reqwest::Client,
    base_url: &str,
) -> Result<String, String> {
    let task_id = args
        .get("task_id")
        .and_then(|v| v.as_str())
        .ok_or("task_id is required")?;
    client
        .delete(format!("{base_url}/api/tasks/{task_id}"))
        .send()
        .await
        .map_err(|e| format!("Request failed: {e}"))?;
    Ok(format!("Task {task_id} deleted"))
}

fn urlencoded(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' | '.' | '~' => c.to_string(),
            ' ' => "+".to_string(),
            _ => format!("%{:02X}", c as u32),
        })
        .collect()
}
