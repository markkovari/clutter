use anyhow::{Context, Result};
use tracing::{info, warn};

/// Embedding client supporting Ollama and OpenAI backends.
pub struct Embedder {
    backend: Backend,
    http: reqwest::Client,
}

enum Backend {
    Ollama { url: String },
    OpenAI { api_key: String },
    OllamaWithFallback { url: String, api_key: String },
}

impl Embedder {
    pub fn new(backend: &str, ollama_url: &str, openai_api_key: &str) -> Self {
        let backend = match backend {
            "openai" if !openai_api_key.is_empty() => Backend::OpenAI {
                api_key: openai_api_key.to_string(),
            },
            "ollama" if !openai_api_key.is_empty() => Backend::OllamaWithFallback {
                url: ollama_url.to_string(),
                api_key: openai_api_key.to_string(),
            },
            _ => Backend::Ollama {
                url: ollama_url.to_string(),
            },
        };
        Self {
            backend,
            http: reqwest::Client::new(),
        }
    }

    /// Embed text, returning None if all backends fail.
    pub async fn embed(&self, text: &str) -> Result<Option<Vec<f32>>> {
        match &self.backend {
            Backend::Ollama { url } => embed_ollama(&self.http, url, text).await,
            Backend::OpenAI { api_key } => embed_openai(&self.http, api_key, text).await,
            Backend::OllamaWithFallback { url, api_key } => {
                match embed_ollama(&self.http, url, text).await? {
                    Some(v) => Ok(Some(v)),
                    None => {
                        info!("Ollama unavailable, falling back to OpenAI");
                        embed_openai(&self.http, api_key, text).await
                    }
                }
            }
        }
    }
}

/// Embed via Ollama's /api/embeddings endpoint (nomic-embed-text model).
async fn embed_ollama(
    http: &reqwest::Client,
    base_url: &str,
    text: &str,
) -> Result<Option<Vec<f32>>> {
    let resp = http
        .post(format!("{base_url}/api/embeddings"))
        .json(&serde_json::json!({
            "model": "nomic-embed-text",
            "prompt": text,
        }))
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await;

    match resp {
        Ok(r) if r.status().is_success() => {
            let body: serde_json::Value = r.json().await.context("Bad JSON from Ollama")?;
            let embedding = body.get("embedding").and_then(|e| e.as_array()).map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_f64().map(|f| f as f32))
                    .collect()
            });
            Ok(embedding)
        }
        Ok(r) => {
            warn!(status = %r.status(), "Ollama returned error");
            Ok(None)
        }
        Err(e) => {
            warn!("Ollama request failed: {e}");
            Ok(None)
        }
    }
}

/// Embed via OpenAI's /v1/embeddings endpoint (text-embedding-3-small model).
async fn embed_openai(
    http: &reqwest::Client,
    api_key: &str,
    text: &str,
) -> Result<Option<Vec<f32>>> {
    if api_key.is_empty() {
        return Ok(None);
    }

    let resp = http
        .post("https://api.openai.com/v1/embeddings")
        .header("Authorization", format!("Bearer {api_key}"))
        .json(&serde_json::json!({
            "model": "text-embedding-3-small",
            "input": text,
        }))
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await;

    match resp {
        Ok(r) if r.status().is_success() => {
            let body: serde_json::Value = r.json().await.context("Bad JSON from OpenAI")?;
            let embedding = body
                .pointer("/data/0/embedding")
                .and_then(|e| e.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_f64().map(|f| f as f32))
                        .collect()
                });
            Ok(embedding)
        }
        Ok(r) => {
            let status = r.status();
            let body = r.text().await.unwrap_or_default();
            warn!(status = %status, "OpenAI returned error: {body}");
            Ok(None)
        }
        Err(e) => {
            warn!("OpenAI request failed: {e}");
            Ok(None)
        }
    }
}
