use anyhow::{Context, Result};
use async_nats::Client;
use futures_util::StreamExt;
use tracing::{error, info, warn};

use crate::events::PipelineEvent;
use crate::store::EventStore;

/// Subscribe to NATS agent pipeline events and store them in SurrealDB.
pub async fn subscribe_and_store(nats_url: &str, store: EventStore) -> Result<()> {
    let client = async_nats::connect(nats_url)
        .await
        .context("Failed to connect to NATS")?;

    info!(url = %nats_url, "Connected to NATS");

    // Subscribe to all agent pipeline events: agent.*.pipeline
    let mut subscriber = client
        .subscribe("agent.*.pipeline")
        .await
        .context("Failed to subscribe to agent events")?;

    info!("Subscribed to agent.*.pipeline");

    while let Some(msg) = subscriber.next().await {
        let payload = String::from_utf8_lossy(&msg.payload);

        match serde_json::from_str::<PipelineEvent>(&payload) {
            Ok(event) => {
                info!(
                    agent = %event.agent_id,
                    stage = %event.stage,
                    status = %event.status,
                    "Event received"
                );

                if let Err(e) = store.store_event(&event).await {
                    error!("Failed to store event: {e}");
                }
            }
            Err(e) => {
                warn!("Failed to parse event: {e} — payload: {payload}");
            }
        }
    }

    Ok(())
}

/// Connect to NATS (non-subscribing, for health checks or publishing).
pub async fn connect(nats_url: &str) -> Result<Client> {
    async_nats::connect(nats_url)
        .await
        .context("Failed to connect to NATS")
}
