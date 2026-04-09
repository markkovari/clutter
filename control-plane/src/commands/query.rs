use clutter_control_plane::store::EventStore;

use anyhow::Result;

use crate::QueryCommands;

pub async fn execute(
    query: QueryCommands,
    surreal_url: String,
    surreal_user: String,
    surreal_pass: String,
) -> Result<()> {
    let store = EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await?;

    match query {
        QueryCommands::Status { agent, limit } => {
            let events = store.get_agent_events(&agent, limit).await?;
            if events.is_empty() {
                println!("No events found for agent '{agent}'");
            } else {
                println!("Events for agent '{agent}' (most recent first):");
                for event in &events {
                    let err = event
                        .error
                        .as_deref()
                        .map(|e| format!(" -- {e}"))
                        .unwrap_or_default();
                    println!(
                        "  [{status}] {stage} @ {ts}{err}",
                        status = event.status,
                        stage = event.stage,
                        ts = event.timestamp.format("%H:%M:%S"),
                    );
                }
            }
        }

        QueryCommands::Failures { hours } => {
            let events = store.get_recent_failures(hours).await?;
            if events.is_empty() {
                println!("No failures in the last {hours}h");
            } else {
                println!("Failures in the last {hours}h:");
                for event in &events {
                    let err = event
                        .error
                        .as_deref()
                        .map(|e| format!(" -- {e}"))
                        .unwrap_or_default();
                    println!(
                        "  [{agent}] {stage} @ {ts}{err}",
                        agent = event.agent_id,
                        stage = event.stage,
                        ts = event.timestamp.format("%H:%M:%S"),
                    );
                }
            }
        }

        QueryCommands::All { limit } => {
            let events = store.get_all_events(limit).await?;
            if events.is_empty() {
                println!("No events found");
            } else {
                for event in &events {
                    let err = event
                        .error
                        .as_deref()
                        .map(|e| format!(" -- {e}"))
                        .unwrap_or_default();
                    println!(
                        "[{agent}] [{status}] {stage} @ {ts}{err}",
                        agent = event.agent_id,
                        status = event.status,
                        stage = event.stage,
                        ts = event.timestamp.format("%H:%M:%S"),
                    );
                }
            }
        }
    }
    Ok(())
}
