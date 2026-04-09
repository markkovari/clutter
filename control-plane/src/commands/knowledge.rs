use clutter_control_plane::store::EventStore;

use anyhow::Result;

use crate::KnowledgeCommands;

pub async fn execute(
    knowledge_cmd: KnowledgeCommands,
    surreal_url: String,
    surreal_user: String,
    surreal_pass: String,
) -> Result<()> {
    let store = EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await?;

    match knowledge_cmd {
        KnowledgeCommands::Search { query, limit } => {
            let results = store.search_knowledge(&query, limit).await?;
            if results.is_empty() {
                println!("No knowledge found for '{query}'");
            } else {
                println!("Knowledge results for '{query}':");
                for chunk in &results {
                    let tags = chunk.tags.join(", ");
                    println!("  [{}] {}", chunk.source, chunk.content);
                    if !tags.is_empty() {
                        println!("    tags: {tags}");
                    }
                }
            }
        }

        KnowledgeCommands::Store {
            content,
            source,
            tag,
        } => {
            let tags: Vec<&str> = tag.iter().map(|s| s.as_str()).collect();
            store
                .store_knowledge(
                    &clutter_control_plane::store::KnowledgeInput::new(&content, &source)
                        .tags(&tags),
                )
                .await?;
            println!("Knowledge stored from source '{source}'");
        }
    }
    Ok(())
}
