use clutter_control_plane::{
    store::EventStore,
    tasks::{Task, TaskStatus},
};

use anyhow::Result;

use crate::TaskCommands;

pub async fn execute(
    task_cmd: TaskCommands,
    surreal_url: String,
    surreal_user: String,
    surreal_pass: String,
) -> Result<()> {
    let store = EventStore::connect(&surreal_url, &surreal_user, &surreal_pass).await?;

    match task_cmd {
        TaskCommands::Add { description } => {
            let task = Task::new(&description);
            let id = store.create_task(&task).await?;
            println!("Task created: {id}");
            println!("  {description}");
        }

        TaskCommands::List { status } => {
            let filter = status.as_deref().and_then(|s| match s {
                "open" => Some(TaskStatus::Open),
                "claimed" => Some(TaskStatus::Claimed),
                "in_progress" => Some(TaskStatus::InProgress),
                "done" => Some(TaskStatus::Done),
                "failed" => Some(TaskStatus::Failed),
                _ => None,
            });

            let tasks = store.list_tasks(filter.as_ref()).await?;
            if tasks.is_empty() {
                println!("No tasks found");
            } else {
                println!("{:<12} {:<15} DESCRIPTION", "STATUS", "CLAIMED BY");
                println!("{}", "-".repeat(60));
                for t in &tasks {
                    let claimed = t.claimed_by.as_deref().unwrap_or("-");
                    let pr = t
                        .pr_url
                        .as_deref()
                        .map(|u| format!(" [PR: {u}]"))
                        .unwrap_or_default();
                    println!("{:<12} {:<15} {}{}", t.status, claimed, t.description, pr);
                }
            }
        }
    }
    Ok(())
}
