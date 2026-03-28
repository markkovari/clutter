use serde_json::{Value, json};

const SERVER_NAME: &str = "clutter";
const SERVER_VERSION: &str = "0.1.0";
const PROTOCOL_VERSION: &str = "2024-11-05";

pub fn initialize_response(id: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {
                "tools": {},
                "resources": {}
            },
            "serverInfo": {
                "name": SERVER_NAME,
                "version": SERVER_VERSION
            }
        }
    })
}

pub fn pong_response(id: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {}
    })
}

pub fn error_response(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

pub fn resources_list(id: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "resources": [
                {
                    "uri": "clutter://projects",
                    "name": "Projects",
                    "description": "List of all projects",
                    "mimeType": "application/json"
                },
                {
                    "uri": "clutter://tasks",
                    "name": "Task Queue",
                    "description": "All tasks across all projects",
                    "mimeType": "application/json"
                },
                {
                    "uri": "clutter://cluster",
                    "name": "Cluster Status",
                    "description": "K8s/Docker cluster nodes, capacity, and agent slots",
                    "mimeType": "application/json"
                }
            ]
        }
    })
}

pub async fn resources_read(
    id: &Value,
    params: &Value,
    client: &reqwest::Client,
    base_url: &str,
) -> Value {
    let uri = params.get("uri").and_then(|u| u.as_str()).unwrap_or("");

    let (endpoint, _description) = match uri {
        "clutter://projects" => ("/api/projects", "Projects"),
        "clutter://tasks" => ("/api/tasks", "Task Queue"),
        "clutter://cluster" => ("/api/cluster", "Cluster Status"),
        _ => {
            return error_response(id.clone(), -32602, &format!("Unknown resource URI: {uri}"));
        }
    };

    match client.get(format!("{base_url}{endpoint}")).send().await {
        Ok(resp) => match resp.text().await {
            Ok(text) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "contents": [{
                        "uri": uri,
                        "mimeType": "application/json",
                        "text": text
                    }]
                }
            }),
            Err(e) => error_response(id.clone(), -32000, &format!("Failed to read response: {e}")),
        },
        Err(e) => error_response(id.clone(), -32000, &format!("Request failed: {e}")),
    }
}
