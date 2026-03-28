use serde_json::{Value, json};
use tokio::process::Command;

pub fn list_tools(id: &Value, namespace: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "tools": [
                {
                    "name": "list_pods",
                    "description": format!("List all pods in namespace '{namespace}'"),
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "label": { "type": "string", "description": "Optional label selector (e.g. app=myapp)" }
                        }
                    }
                },
                {
                    "name": "get_pod_logs",
                    "description": "Get logs from a pod",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "pod": { "type": "string", "description": "Pod name" },
                            "container": { "type": "string", "description": "Container name (optional)" },
                            "tail": { "type": "integer", "description": "Number of lines (default 100)" }
                        },
                        "required": ["pod"]
                    }
                },
                {
                    "name": "describe_pod",
                    "description": "Get detailed information about a pod (events, conditions, containers)",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "pod": { "type": "string", "description": "Pod name" }
                        },
                        "required": ["pod"]
                    }
                },
                {
                    "name": "list_deployments",
                    "description": format!("List deployments in namespace '{namespace}'"),
                    "inputSchema": { "type": "object", "properties": {} }
                },
                {
                    "name": "list_services",
                    "description": format!("List services in namespace '{namespace}'"),
                    "inputSchema": { "type": "object", "properties": {} }
                },
                {
                    "name": "get_events",
                    "description": format!("Get recent events in namespace '{namespace}'"),
                    "inputSchema": { "type": "object", "properties": {} }
                },
                {
                    "name": "helm_status",
                    "description": format!("Get helm release status in namespace '{namespace}'"),
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "release": { "type": "string", "description": "Release name (default: app)" }
                        }
                    }
                },
                {
                    "name": "helm_test",
                    "description": "Run helm tests for a release and return results",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "release": { "type": "string", "description": "Release name (default: app)" }
                        }
                    }
                },
                {
                    "name": "kubectl_get",
                    "description": "Run kubectl get for any resource type",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "resource": { "type": "string", "description": "Resource type (e.g. pods, deployments, configmaps, secrets, jobs)" },
                            "name": { "type": "string", "description": "Optional specific resource name" },
                            "output": { "type": "string", "description": "Output format: wide, yaml, json (default: wide)" }
                        },
                        "required": ["resource"]
                    }
                },
                {
                    "name": "kubectl_apply",
                    "description": "Apply a YAML manifest to the namespace",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "yaml": { "type": "string", "description": "YAML content to apply" }
                        },
                        "required": ["yaml"]
                    }
                }
            ]
        }
    })
}

pub async fn call_tool(id: &Value, params: &Value, namespace: &str) -> Value {
    let tool_name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));

    let result = match tool_name {
        "list_pods" => tool_list_pods(&args, namespace).await,
        "get_pod_logs" => tool_get_pod_logs(&args, namespace).await,
        "describe_pod" => tool_describe_pod(&args, namespace).await,
        "list_deployments" => run_kubectl(&["get", "deployments", "-o", "wide"], namespace).await,
        "list_services" => run_kubectl(&["get", "services", "-o", "wide"], namespace).await,
        "get_events" => {
            run_kubectl(&["get", "events", "--sort-by=.lastTimestamp"], namespace).await
        }
        "helm_status" => tool_helm_status(&args, namespace).await,
        "helm_test" => tool_helm_test(&args, namespace).await,
        "kubectl_get" => tool_kubectl_get(&args, namespace).await,
        "kubectl_apply" => tool_kubectl_apply(&args, namespace).await,
        _ => Err(format!("Unknown tool: {tool_name}")),
    };

    match result {
        Ok(text) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{ "type": "text", "text": text }]
            }
        }),
        Err(e) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{ "type": "text", "text": format!("Error: {e}") }],
                "isError": true
            }
        }),
    }
}

async fn run_kubectl(args: &[&str], namespace: &str) -> Result<String, String> {
    let mut cmd_args = vec!["-n", namespace];
    cmd_args.extend_from_slice(args);

    let output = Command::new("kubectl")
        .args(&cmd_args)
        .output()
        .await
        .map_err(|e| format!("kubectl failed: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    if !output.status.success() {
        Err(format!("{stdout}\n{stderr}").trim().to_string())
    } else {
        Ok(if stdout.is_empty() { stderr } else { stdout })
    }
}

async fn tool_list_pods(args: &Value, namespace: &str) -> Result<String, String> {
    let label = args.get("label").and_then(|v| v.as_str());
    let mut kubectl_args = vec!["get", "pods", "-o", "wide"];
    if let Some(l) = label {
        kubectl_args.push("-l");
        kubectl_args.push(l);
    }
    run_kubectl(&kubectl_args, namespace).await
}

async fn tool_get_pod_logs(args: &Value, namespace: &str) -> Result<String, String> {
    let pod = args
        .get("pod")
        .and_then(|v| v.as_str())
        .ok_or("pod is required")?;
    let tail = args.get("tail").and_then(|v| v.as_u64()).unwrap_or(100);
    let tail_str = tail.to_string();

    let mut kubectl_args = vec!["logs", pod, "--tail", &tail_str];

    let container;
    if let Some(c) = args.get("container").and_then(|v| v.as_str()) {
        container = c.to_string();
        kubectl_args.push("-c");
        kubectl_args.push(&container);
    }

    run_kubectl(&kubectl_args, namespace).await
}

async fn tool_describe_pod(args: &Value, namespace: &str) -> Result<String, String> {
    let pod = args
        .get("pod")
        .and_then(|v| v.as_str())
        .ok_or("pod is required")?;
    run_kubectl(&["describe", "pod", pod], namespace).await
}

async fn tool_helm_status(args: &Value, namespace: &str) -> Result<String, String> {
    let release = args
        .get("release")
        .and_then(|v| v.as_str())
        .unwrap_or("app");

    let output = Command::new("helm")
        .args(["status", release, "--namespace", namespace])
        .output()
        .await
        .map_err(|e| format!("helm failed: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    if !output.status.success() {
        Err(format!("{stdout}\n{stderr}").trim().to_string())
    } else {
        Ok(stdout)
    }
}

async fn tool_helm_test(args: &Value, namespace: &str) -> Result<String, String> {
    let release = args
        .get("release")
        .and_then(|v| v.as_str())
        .unwrap_or("app");

    let output = Command::new("helm")
        .args(["test", release, "--namespace", namespace, "--logs"])
        .output()
        .await
        .map_err(|e| format!("helm test failed: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let combined = format!("{stdout}\n{stderr}").trim().to_string();

    if output.status.success() {
        Ok(format!("Tests PASSED\n\n{combined}"))
    } else {
        Ok(format!("Tests FAILED\n\n{combined}"))
    }
}

async fn tool_kubectl_get(args: &Value, namespace: &str) -> Result<String, String> {
    let resource = args
        .get("resource")
        .and_then(|v| v.as_str())
        .ok_or("resource is required")?;
    let name = args.get("name").and_then(|v| v.as_str());
    let output_fmt = args
        .get("output")
        .and_then(|v| v.as_str())
        .unwrap_or("wide");

    let mut kubectl_args = vec!["get", resource, "-o", output_fmt];
    if let Some(n) = name {
        kubectl_args.push(n);
    }
    run_kubectl(&kubectl_args, namespace).await
}

async fn tool_kubectl_apply(args: &Value, namespace: &str) -> Result<String, String> {
    let yaml = args
        .get("yaml")
        .and_then(|v| v.as_str())
        .ok_or("yaml is required")?;

    let output = Command::new("kubectl")
        .args(["-n", namespace, "apply", "-f", "-"])
        .kill_on_drop(true)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("kubectl apply failed: {e}"))?;

    // Write YAML to stdin
    use tokio::io::AsyncWriteExt;
    let mut child = output;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(yaml.as_bytes())
            .await
            .map_err(|e| format!("stdin write failed: {e}"))?;
        drop(stdin);
    }

    let result = child
        .wait_with_output()
        .await
        .map_err(|e| format!("wait failed: {e}"))?;
    let stdout = String::from_utf8_lossy(&result.stdout).to_string();
    let stderr = String::from_utf8_lossy(&result.stderr).to_string();

    if result.status.success() {
        Ok(stdout)
    } else {
        Err(format!("{stdout}\n{stderr}").trim().to_string())
    }
}
