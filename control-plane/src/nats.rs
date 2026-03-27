use anyhow::{Context, Result};
use async_nats::Client;
use futures_util::StreamExt;
use tracing::{error, info, warn};

use crate::broadcast::{Broadcaster, WsEvent};
use crate::events::PipelineEvent;
use crate::store::EventStore;

/// Subscribe to NATS agent pipeline events, store them in SurrealDB, and
/// fan them out over the WebSocket broadcaster for live dashboard updates.
pub async fn subscribe_store_and_broadcast(
    nats_url: &str,
    store: EventStore,
    broadcaster: Broadcaster,
) -> Result<()> {
    let client = async_nats::connect(nats_url)
        .await
        .context("Failed to connect to NATS")?;

    info!(url = %nats_url, "Connected to NATS");

    let mut subscriber = client
        .subscribe("agent.*.pipeline")
        .await
        .context("Failed to subscribe to agent.*.pipeline")?;

    info!("Subscribed to agent.*.pipeline");

    while let Some(msg) = subscriber.next().await {
        let payload = String::from_utf8_lossy(&msg.payload);

        match serde_json::from_str::<PipelineEvent>(&payload) {
            Ok(event) => {
                info!(
                    agent = %event.agent_id,
                    stage = %event.stage,
                    status = %event.status,
                    "Pipeline event received"
                );

                // Persist
                if let Err(e) = store.store_event(&event).await {
                    error!("Failed to store event: {e}");
                }

                // Broadcast to WebSocket clients
                let _ = broadcaster.send(WsEvent::PipelineEvent {
                    agent_id: event.agent_id.clone(),
                    task_id: event.task_id.clone(),
                    stage: event.stage.clone(),
                    status: event.status.to_string(),
                    error: event.error.clone(),
                    timestamp: event.timestamp.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
                });
            }
            Err(e) => {
                warn!("Failed to parse pipeline event: {e} — payload: {payload}");
            }
        }
    }

    Ok(())
}

/// Subscribe only (no broadcast) — used by the Run/Swarm commands that
/// don't have a broadcaster.
pub async fn subscribe_and_store(nats_url: &str, store: EventStore) -> Result<()> {
    // Create a throwaway broadcaster that nobody subscribes to
    let (tx, _rx) = tokio::sync::broadcast::channel(1);
    subscribe_store_and_broadcast(nats_url, store, tx).await
}

/// Connect to NATS (non-subscribing, for health checks or publishing).
pub async fn connect(nats_url: &str) -> Result<Client> {
    async_nats::connect(nats_url)
        .await
        .context("Failed to connect to NATS")
}

/// Publish a `tasks.available` notification so waiting workers wake immediately.
/// The payload is the task ID (UTF-8 string).
pub async fn publish_task_available(nats_url: &str, task_id: &str) -> Result<()> {
    let client = async_nats::connect(nats_url)
        .await
        .context("Failed to connect to NATS for task notification")?;
    client
        .publish("tasks.available", task_id.to_owned().into())
        .await
        .context("Failed to publish tasks.available")?;
    Ok(())
}

/// Subscribe to `tasks.available` and return the next message payload.
/// Used by agent workers to wake up when a new task is enqueued.
pub async fn wait_for_task(client: &Client) -> Result<String> {
    let mut sub = client
        .subscribe("tasks.available")
        .await
        .context("Failed to subscribe to tasks.available")?;
    if let Some(msg) = sub.next().await {
        return Ok(String::from_utf8_lossy(&msg.payload).into_owned());
    }
    anyhow::bail!("tasks.available subscription ended unexpectedly")
}
