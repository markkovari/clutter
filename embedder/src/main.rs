mod embed;

use anyhow::{Context, Result};
use clap::Parser;
use futures_util::StreamExt;
use tracing::{info, warn};

#[derive(Parser)]
#[command(
    name = "clutter-embedder",
    about = "Vector embedding service for agent conversations"
)]
struct Args {
    #[arg(long, env = "NATS_URL", default_value = "nats://localhost:4222")]
    nats_url: String,

    #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
    surreal_url: String,

    #[arg(long, env = "SURREAL_USER", default_value = "root")]
    surreal_user: String,

    #[arg(long, env = "SURREAL_PASS", default_value = "root")]
    surreal_pass: String,

    /// Embedding backend: "ollama" or "openai"
    #[arg(long, env = "EMBEDDING_BACKEND", default_value = "ollama")]
    backend: String,

    /// Ollama server URL
    #[arg(long, env = "OLLAMA_URL", default_value = "http://ollama:11434")]
    ollama_url: String,

    /// OpenAI API key (fallback when ollama is unavailable)
    #[arg(long, env = "OPENAI_API_KEY", default_value = "")]
    openai_api_key: String,

    /// Characters per chunk
    #[arg(long, env = "CHUNK_SIZE", default_value = "512")]
    chunk_size: usize,

    /// Overlap between chunks in characters
    #[arg(long, env = "CHUNK_OVERLAP", default_value = "64")]
    chunk_overlap: usize,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let args = Args::parse();

    // ── Connect to NATS ──────────────────────────────────────────────────
    info!(url = %args.nats_url, "Connecting to NATS");
    let nc = async_nats::connect(&args.nats_url)
        .await
        .context("Failed to connect to NATS")?;
    info!("Connected to NATS");

    // ── Connect to SurrealDB ─────────────────────────────────────────────
    info!(url = %args.surreal_url, "Connecting to SurrealDB");
    let db = surrealdb::engine::any::connect(&args.surreal_url)
        .await
        .context("Failed to connect to SurrealDB")?;

    db.signin(surrealdb::opt::auth::Root {
        username: &args.surreal_user,
        password: &args.surreal_pass,
    })
    .await
    .context("Failed to sign in to SurrealDB")?;

    db.use_ns("clutter")
        .use_db("clutter")
        .await
        .context("Failed to select namespace/database")?;

    // ── Ensure schema ────────────────────────────────────────────────────
    db.query(
        "DEFINE TABLE IF NOT EXISTS knowledge SCHEMAFULL;
         DEFINE FIELD IF NOT EXISTS content ON knowledge TYPE string;
         DEFINE FIELD IF NOT EXISTS source ON knowledge TYPE string;
         DEFINE FIELD IF NOT EXISTS agent_id ON knowledge TYPE string;
         DEFINE FIELD IF NOT EXISTS role ON knowledge TYPE string;
         DEFINE FIELD IF NOT EXISTS tags ON knowledge TYPE array;
         DEFINE FIELD IF NOT EXISTS embedding ON knowledge TYPE option<array>;
         DEFINE FIELD IF NOT EXISTS created_at ON knowledge TYPE datetime;",
    )
    .await
    .context("Failed to define schema")?;
    info!("Schema ready");

    // ── Build embedder ───────────────────────────────────────────────────
    let embedder = embed::Embedder::new(&args.backend, &args.ollama_url, &args.openai_api_key);

    // ── Subscribe and process ────────────────────────────────────────────
    let mut sub = nc
        .subscribe("agent.*.conversation")
        .await
        .context("Failed to subscribe")?;
    info!("Subscribed to agent.*.conversation — waiting for messages");

    while let Some(msg) = sub.next().await {
        if let Err(e) = handle_message(
            &msg.payload,
            &db,
            &embedder,
            args.chunk_size,
            args.chunk_overlap,
        )
        .await
        {
            warn!("Failed to process message: {e:#}");
        }
    }

    Ok(())
}

#[derive(serde::Deserialize)]
struct ConversationMessage {
    agent_id: String,
    task_id: String,
    role: String,
    content: String,
}

async fn handle_message(
    payload: &[u8],
    db: &surrealdb::Surreal<surrealdb::engine::any::Any>,
    embedder: &embed::Embedder,
    chunk_size: usize,
    chunk_overlap: usize,
) -> Result<()> {
    let msg: ConversationMessage = serde_json::from_slice(payload).context("Bad JSON from NATS")?;

    if msg.content.is_empty() {
        return Ok(());
    }

    let chunks = chunk_text(&msg.content, chunk_size, chunk_overlap);
    info!(
        chunks = chunks.len(),
        agent = %msg.agent_id,
        task = %msg.task_id,
        role = %msg.role,
        "Embedding conversation chunks"
    );

    let tags = vec![
        "conversation".to_string(),
        msg.role.clone(),
        msg.agent_id.clone(),
    ];

    for chunk in &chunks {
        let vector = match embedder.embed(chunk).await {
            Ok(v) => v,
            Err(e) => {
                warn!("Embedding failed, storing without vector: {e}");
                None
            }
        };

        let embedding_param = match &vector {
            Some(v) => serde_json::Value::Array(v.iter().map(|f| serde_json::json!(f)).collect()),
            None => serde_json::Value::Null,
        };

        let bindings = serde_json::json!({
            "content": chunk,
            "source": &msg.task_id,
            "agent_id": &msg.agent_id,
            "role": &msg.role,
            "tags": &tags,
            "embedding": embedding_param,
        });

        db.query(
            "CREATE knowledge SET
                content = $content,
                source = $source,
                agent_id = $agent_id,
                role = $role,
                tags = $tags,
                embedding = $embedding,
                created_at = time::now()",
        )
        .bind(bindings)
        .await
        .context("Failed to write knowledge chunk")?;
    }

    info!(
        chunks = chunks.len(),
        agent = %msg.agent_id,
        "Stored knowledge chunks"
    );
    Ok(())
}

/// Split text into overlapping chunks.
fn chunk_text(text: &str, size: usize, overlap: usize) -> Vec<String> {
    if text.len() <= size {
        return vec![text.to_string()];
    }
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let end = (start + size).min(text.len());
        chunks.push(text[start..end].to_string());
        start += size.saturating_sub(overlap);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_chunk_small_text() {
        let chunks = chunk_text("hello", 512, 64);
        assert_eq!(chunks, vec!["hello"]);
    }

    #[test]
    fn test_chunk_exact_size() {
        let text = "a".repeat(512);
        let chunks = chunk_text(&text, 512, 64);
        assert_eq!(chunks.len(), 1);
    }

    #[test]
    fn test_chunk_overlap() {
        let text = "a".repeat(1000);
        let chunks = chunk_text(&text, 512, 64);
        assert_eq!(chunks.len(), 3); // 0..512, 448..960, 896..1000
        assert_eq!(chunks[0].len(), 512);
        assert_eq!(chunks[1].len(), 512);
        assert_eq!(chunks[2].len(), 104);
    }
}
