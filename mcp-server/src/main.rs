mod protocol;
mod tools;

use anyhow::Result;
use clap::Parser;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tracing::debug;

#[derive(Parser)]
#[command(
    name = "clutter-mcp",
    about = "MCP server for Clutter agent orchestration"
)]
struct Args {
    /// Control-plane API URL
    #[arg(long, env = "CLUTTER_URL", default_value = "http://localhost:3001")]
    url: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let args = Args::parse();
    let client = reqwest::Client::new();
    let base_url = args.url;

    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut reader = BufReader::new(stdin);
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            break; // EOF
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        debug!(request = %trimmed, "MCP request");

        let request: serde_json::Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_response = protocol::error_response(
                    serde_json::Value::Null,
                    -32700,
                    &format!("Parse error: {e}"),
                );
                let out = serde_json::to_string(&err_response)? + "\n";
                stdout.write_all(out.as_bytes()).await?;
                stdout.flush().await?;
                continue;
            }
        };

        let response = handle_request(&request, &client, &base_url).await;
        let out = serde_json::to_string(&response)? + "\n";
        debug!(response = %out.trim(), "MCP response");
        stdout.write_all(out.as_bytes()).await?;
        stdout.flush().await?;
    }

    Ok(())
}

async fn handle_request(
    request: &serde_json::Value,
    client: &reqwest::Client,
    base_url: &str,
) -> serde_json::Value {
    let id = request
        .get("id")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let method = request.get("method").and_then(|m| m.as_str()).unwrap_or("");

    match method {
        "initialize" => protocol::initialize_response(&id),
        "initialized" => serde_json::Value::Null, // notification, no response
        "ping" => protocol::pong_response(&id),
        "tools/list" => tools::list_tools(&id),
        "tools/call" => {
            let params = request.get("params").cloned().unwrap_or_default();
            tools::call_tool(&id, &params, client, base_url).await
        }
        "resources/list" => protocol::resources_list(&id),
        "resources/read" => {
            let params = request.get("params").cloned().unwrap_or_default();
            protocol::resources_read(&id, &params, client, base_url).await
        }
        _ => protocol::error_response(id, -32601, &format!("Method not found: {method}")),
    }
}
