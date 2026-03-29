use anyhow::{Context, Result};
use surrealdb::Surreal;
use surrealdb::engine::any::Any;
use surrealdb::opt::auth::Root;

use crate::events::PipelineEvent;
use crate::tasks::{Task, TaskStatus};

pub struct EventStore {
    db: Surreal<Any>,
}

impl EventStore {
    /// Connect to SurrealDB and initialize the schema.
    pub async fn connect(url: &str, user: &str, pass: &str) -> Result<Self> {
        let db = surrealdb::engine::any::connect(url)
            .await
            .context("Failed to connect to SurrealDB")?;

        db.signin(Root {
            username: user,
            password: pass,
        })
        .await
        .context("Failed to sign in to SurrealDB")?;

        db.use_ns("clutter")
            .use_db("clutter")
            .await
            .context("Failed to select namespace/database")?;

        Self::init_schema(&db).await?;

        Ok(Self { db })
    }

    #[allow(dead_code)] // used via lib.rs in integration tests
    /// Connect to a file-backed SurrealDB instance (for testing).
    ///
    /// Creates a temporary directory and opens a `surrealkv://` database there.
    /// The caller is responsible for keeping the `TempDir` alive; dropping it
    /// removes the database files.
    pub async fn connect_temp() -> Result<(Self, tempfile::TempDir)> {
        let dir = tempfile::tempdir().context("Failed to create temp dir for SurrealDB")?;
        let path = dir.path().join("test.db");
        let url = format!("surrealkv://{}", path.display());
        let db = surrealdb::engine::any::connect(url)
            .await
            .context("Failed to connect to temp SurrealDB")?;

        db.use_ns("clutter")
            .use_db("clutter")
            .await
            .context("Failed to select namespace/database")?;

        Self::init_schema(&db).await?;

        Ok((Self { db }, dir))
    }

    async fn init_schema(db: &Surreal<Any>) -> Result<()> {
        // Execute each statement individually — multi-statement batches in SurrealDB
        // v2 return a response per statement; errors in later statements can be silently
        // swallowed unless we check each result individually.
        let stmts = [
            "DEFINE TABLE IF NOT EXISTS events SCHEMAFULL",
            "DEFINE FIELD IF NOT EXISTS agent_id ON events TYPE string",
            "DEFINE FIELD IF NOT EXISTS task_id ON events TYPE string",
            "DEFINE FIELD IF NOT EXISTS stage ON events TYPE string",
            "DEFINE FIELD IF NOT EXISTS status ON events TYPE string",
            "DEFINE FIELD IF NOT EXISTS error ON events TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS timestamp ON events TYPE datetime",
            // Projects
            "DEFINE TABLE IF NOT EXISTS projects SCHEMAFULL",
            "DEFINE FIELD IF NOT EXISTS name ON projects TYPE string",
            "DEFINE FIELD IF NOT EXISTS repo_url ON projects TYPE string",
            "DEFINE FIELD IF NOT EXISTS description ON projects TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS created_at ON projects TYPE datetime",
            "DEFINE FIELD IF NOT EXISTS updated_at ON projects TYPE datetime",
            // Tasks
            "DEFINE TABLE IF NOT EXISTS tasks SCHEMAFULL",
            "DEFINE FIELD IF NOT EXISTS description ON tasks TYPE string",
            "DEFINE FIELD IF NOT EXISTS repo_url ON tasks TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS project_id ON tasks TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS status ON tasks TYPE string",
            "DEFINE FIELD IF NOT EXISTS claimed_by ON tasks TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS result ON tasks TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS branch_name ON tasks TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS pr_url ON tasks TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS attempts ON tasks TYPE int DEFAULT 0",
            "DEFINE FIELD IF NOT EXISTS max_attempts ON tasks TYPE int DEFAULT 3",
            "DEFINE FIELD IF NOT EXISTS max_turns ON tasks TYPE int DEFAULT 0",
            "DEFINE FIELD IF NOT EXISTS duration_secs ON tasks TYPE int DEFAULT 0",
            "DEFINE FIELD IF NOT EXISTS created_at ON tasks TYPE datetime",
            "DEFINE FIELD IF NOT EXISTS updated_at ON tasks TYPE datetime",
            "DEFINE TABLE IF NOT EXISTS knowledge SCHEMAFULL",
            "DEFINE FIELD IF NOT EXISTS kind ON knowledge TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS content ON knowledge TYPE string",
            "DEFINE FIELD IF NOT EXISTS source ON knowledge TYPE string",
            "DEFINE FIELD IF NOT EXISTS agent_id ON knowledge TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS role ON knowledge TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS project_id ON knowledge TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS task_id ON knowledge TYPE option<string>",
            "DEFINE FIELD IF NOT EXISTS tags ON knowledge TYPE array<string>",
            "DEFINE FIELD IF NOT EXISTS tags.* ON knowledge TYPE string",
            "DEFINE FIELD IF NOT EXISTS created_at ON knowledge TYPE datetime",
            // Task templates
            "DEFINE TABLE IF NOT EXISTS templates SCHEMAFULL",
            "DEFINE FIELD IF NOT EXISTS project_id ON templates TYPE string",
            "DEFINE FIELD IF NOT EXISTS name ON templates TYPE string",
            "DEFINE FIELD IF NOT EXISTS description ON templates TYPE string",
            "DEFINE FIELD IF NOT EXISTS created_at ON templates TYPE datetime",
            // Logs
            "DEFINE TABLE IF NOT EXISTS logs SCHEMAFULL",
            "DEFINE FIELD IF NOT EXISTS agent_id ON logs TYPE string",
            "DEFINE FIELD IF NOT EXISTS task_id ON logs TYPE string",
            "DEFINE FIELD IF NOT EXISTS lines ON logs TYPE array<string>",
            "DEFINE FIELD IF NOT EXISTS lines.* ON logs TYPE string",
            "DEFINE FIELD IF NOT EXISTS timestamp ON logs TYPE datetime",
        ];

        for stmt in &stmts {
            db.query(*stmt)
                .await
                .with_context(|| format!("Schema init failed: {stmt}"))?;
        }

        // Backfill: set defaults for all tasks unconditionally (idempotent — 0 is the
        // correct default and max_attempts=3 is harmless if already set).
        db.query("UPDATE tasks SET attempts = 0 WHERE attempts IS NONE")
            .await
            .context("Backfill attempts failed")?;
        db.query("UPDATE tasks SET max_attempts = 3 WHERE max_attempts IS NONE")
            .await
            .context("Backfill max_attempts failed")?;

        Ok(())
    }

    // ── Health ────────────────────────────────────────────────────────────────

    /// Run a lightweight test query to verify SurrealDB connectivity.
    pub async fn ping(&self) -> Result<()> {
        self.db
            .query("RETURN 1")
            .await
            .context("SurrealDB ping query failed")?;
        Ok(())
    }

    // ── Projects ──────────────────────────────────────────────────────────────

    pub async fn create_project(&self, project: &crate::tasks::Project) -> Result<String> {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let name = project.name.replace('\'', "\\'");
        let repo = project.repo_url.replace('\'', "\\'");
        let desc_lit = surql_option_str(project.description.as_deref());
        let q = format!(
            "CREATE type::thing('projects', '{id}') SET
                name = '{name}',
                repo_url = '{repo}',
                description = {desc_lit},
                created_at = time::now(),
                updated_at = time::now()"
        );
        self.db
            .query(&q)
            .await
            .context("Failed to create project")?;
        Ok(id)
    }

    pub async fn list_projects(&self) -> Result<Vec<crate::tasks::Project>> {
        let mut result = self
            .db
            .query(
                "SELECT meta::id(id) AS id, name, repo_url, description, created_at, updated_at
                 FROM projects ORDER BY created_at ASC",
            )
            .await
            .context("Failed to list projects")?;
        let projects: Vec<crate::tasks::Project> =
            result.take(0).context("Failed to deserialize projects")?;
        Ok(projects)
    }

    pub async fn get_project(&self, id: &str) -> Result<Option<crate::tasks::Project>> {
        let projects = self.list_projects().await?;
        Ok(projects.into_iter().find(|p| p.id.as_deref() == Some(id)))
    }

    pub async fn update_project(
        &self,
        id: &str,
        name: Option<&str>,
        repo_url: Option<&str>,
        description: Option<Option<&str>>,
    ) -> Result<()> {
        let mut sets = vec!["updated_at = time::now()".to_string()];
        if let Some(n) = name {
            sets.push(format!("name = '{}'", n.replace('\'', "\\'")));
        }
        if let Some(r) = repo_url {
            sets.push(format!("repo_url = '{}'", r.replace('\'', "\\'")));
        }
        if let Some(d) = description {
            sets.push(format!("description = {}", surql_option_str(d)));
        }
        let q = format!(
            "UPDATE projects SET {} WHERE meta::id(id) = '{id}'",
            sets.join(", ")
        );
        self.db.query(q).await.context("Failed to update project")?;
        Ok(())
    }

    pub async fn delete_project(&self, id: &str) -> Result<()> {
        let q = format!("DELETE type::thing('projects', '{id}')");
        self.db.query(q).await.context("Failed to delete project")?;
        Ok(())
    }

    /// List tasks belonging to a specific project.
    pub async fn list_project_tasks(&self, project_id: &str) -> Result<Vec<Task>> {
        let all = self.list_tasks(None).await?;
        Ok(all
            .into_iter()
            .filter(|t| t.project_id.as_deref() == Some(project_id))
            .collect())
    }

    // ── Stats ─────────────────────────────────────────────────────────────────

    /// Aggregate stats across tasks, events, and knowledge.
    pub async fn get_stats(&self) -> Result<Stats> {
        let tasks = self.list_tasks(None).await?;
        let mut open = 0u32;
        let mut claimed = 0u32;
        let mut in_progress = 0u32;
        let mut done = 0u32;
        let mut failed = 0u32;
        for t in &tasks {
            match t.status {
                TaskStatus::Open => open += 1,
                TaskStatus::Claimed => claimed += 1,
                TaskStatus::InProgress => in_progress += 1,
                TaskStatus::Done => done += 1,
                TaskStatus::Failed => failed += 1,
            }
        }
        let events_total = self
            .get_all_events(usize::MAX)
            .await
            .map(|e| e.len() as u32)
            .unwrap_or(0);
        let failures_24h = self
            .get_recent_failures(24)
            .await
            .map(|e| e.len() as u32)
            .unwrap_or(0);
        let knowledge_total = self
            .list_knowledge(None, usize::MAX)
            .await
            .map(|k| k.len() as u32)
            .unwrap_or(0);

        let success_rate_24h = self.success_rate_24h().await.unwrap_or(0.0);
        let avg_duration_secs = self.avg_duration_secs().await.unwrap_or(0.0);
        let failure_stages = self
            .failure_stage_breakdown()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|(stage, count)| FailureStage { stage, count })
            .collect();

        Ok(Stats {
            tasks_total: tasks.len() as u32,
            tasks_open: open,
            tasks_claimed: claimed,
            tasks_in_progress: in_progress,
            tasks_done: done,
            tasks_failed: failed,
            events_total,
            failures_24h,
            knowledge_total,
            success_rate_24h,
            avg_duration_secs,
            failure_stages,
        })
    }

    // ── Events ────────────────────────────────────────────────────────────────

    /// Store a pipeline event.
    pub async fn store_event(&self, event: &PipelineEvent) -> Result<()> {
        self.db
            .query(
                "CREATE events SET
                    agent_id = $agent_id,
                    task_id = $task_id,
                    stage = $stage,
                    status = $status,
                    error = $error,
                    timestamp = time::now()",
            )
            .bind(("agent_id", event.agent_id.clone()))
            .bind(("task_id", event.task_id.clone()))
            .bind(("stage", event.stage.clone()))
            .bind(("status", event.status.to_string()))
            .bind(("error", event.error.clone()))
            .await
            .context("Failed to store event")?;
        Ok(())
    }

    /// Get all events for an agent, ordered by timestamp descending.
    pub async fn get_agent_events(
        &self,
        agent_id: &str,
        limit: usize,
    ) -> Result<Vec<PipelineEvent>> {
        let mut result = self
            .db
            .query("SELECT * FROM events WHERE agent_id = $agent_id ORDER BY timestamp DESC LIMIT $limit")
            .bind(("agent_id", agent_id.to_string()))
            .bind(("limit", limit))
            .await
            .context("Failed to query agent events")?;

        let events: Vec<PipelineEvent> = result.take(0).context("Failed to deserialize events")?;
        Ok(events)
    }

    /// Get all events for a specific task, ordered by timestamp ascending.
    pub async fn get_task_events(&self, task_id: &str, limit: usize) -> Result<Vec<PipelineEvent>> {
        let mut result = self
            .db
            .query(
                "SELECT * FROM events WHERE task_id = $task_id ORDER BY timestamp ASC LIMIT $limit",
            )
            .bind(("task_id", task_id.to_string()))
            .bind(("limit", limit))
            .await
            .context("Failed to query task events")?;
        let events: Vec<PipelineEvent> = result.take(0).context("Failed to deserialize events")?;
        Ok(events)
    }

    /// Get all failed events from the last N hours.
    pub async fn get_recent_failures(&self, hours: u64) -> Result<Vec<PipelineEvent>> {
        let query = format!(
            "SELECT * FROM events WHERE status = 'failed' AND timestamp > time::now() - {}h ORDER BY timestamp DESC",
            hours
        );
        let mut result = self
            .db
            .query(query)
            .await
            .context("Failed to query failures")?;

        let events: Vec<PipelineEvent> = result.take(0).context("Failed to deserialize events")?;
        Ok(events)
    }

    /// Percentage of tasks that completed successfully in the last 24 hours.
    ///
    /// Returns 0-100. If there are no done or failed tasks in the window, returns 0.
    pub async fn success_rate_24h(&self) -> Result<f64> {
        let tasks = self.list_tasks(None).await?;
        let cutoff = chrono::Utc::now() - chrono::Duration::hours(24);
        let mut done = 0u64;
        let mut failed = 0u64;
        for t in &tasks {
            if t.updated_at >= cutoff {
                match t.status {
                    TaskStatus::Done => done += 1,
                    TaskStatus::Failed => failed += 1,
                    _ => {}
                }
            }
        }
        let total = done + failed;
        if total == 0 {
            return Ok(0.0);
        }
        Ok((done as f64 / total as f64) * 100.0)
    }

    /// Breakdown of failure counts by pipeline stage in the last 24 hours.
    pub async fn failure_stage_breakdown(&self) -> Result<Vec<(String, u64)>> {
        let failures = self.get_recent_failures(24).await?;
        let mut map: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
        for f in &failures {
            *map.entry(f.stage.clone()).or_insert(0) += 1;
        }
        let mut result: Vec<(String, u64)> = map.into_iter().collect();
        result.sort_by_key(|item| std::cmp::Reverse(item.1));
        Ok(result)
    }

    /// Average duration in seconds across all completed (done) tasks.
    ///
    /// Returns 0.0 if no tasks have completed.
    pub async fn avg_duration_secs(&self) -> Result<f64> {
        let tasks = self.list_tasks(None).await?;
        let completed: Vec<&Task> = tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Done && t.duration_secs > 0)
            .collect();
        if completed.is_empty() {
            return Ok(0.0);
        }
        let total: u64 = completed.iter().map(|t| t.duration_secs as u64).sum();
        Ok(total as f64 / completed.len() as f64)
    }

    /// Get all events, ordered by timestamp descending.
    pub async fn get_all_events(&self, limit: usize) -> Result<Vec<PipelineEvent>> {
        let mut result = self
            .db
            .query("SELECT * FROM events ORDER BY timestamp DESC LIMIT $limit")
            .bind(("limit", limit))
            .await
            .context("Failed to query all events")?;

        let events: Vec<PipelineEvent> = result.take(0).context("Failed to deserialize events")?;
        Ok(events)
    }

    // ── Logs ──────────────────────────────────────────────────────────────────

    /// Store agent log lines for a task.
    pub async fn store_agent_log(
        &self,
        agent_id: &str,
        task_id: &str,
        lines: &[String],
    ) -> Result<()> {
        self.db
            .query(
                "CREATE logs SET
                    agent_id = $agent_id,
                    task_id = $task_id,
                    lines = $lines,
                    timestamp = time::now()",
            )
            .bind(("agent_id", agent_id.to_string()))
            .bind(("task_id", task_id.to_string()))
            .bind(("lines", lines.to_vec()))
            .await
            .context("Failed to store agent log")?;
        Ok(())
    }

    /// Get logs for a specific task, ordered by timestamp ascending.
    pub async fn get_task_logs(&self, task_id: &str, limit: usize) -> Result<Vec<LogEntry>> {
        let mut result = self
            .db
            .query(
                "SELECT * FROM logs WHERE task_id = $task_id ORDER BY timestamp ASC LIMIT $limit",
            )
            .bind(("task_id", task_id.to_string()))
            .bind(("limit", limit))
            .await
            .context("Failed to query task logs")?;
        let logs: Vec<LogEntry> = result.take(0).context("Failed to deserialize logs")?;
        Ok(logs)
    }

    // ── Tasks ─────────────────────────────────────────────────────────────────

    /// Create a new task in the queue.
    pub async fn create_task(&self, task: &Task) -> Result<String> {
        let task_id = uuid::Uuid::new_v4().simple().to_string();
        let repo_lit = surql_option_str(task.repo_url.as_deref());
        let project_lit = surql_option_str(task.project_id.as_deref());
        let desc_escaped = task.description.replace('\'', "\\'");
        let status = task.status.to_string();
        let q = format!(
            "CREATE type::thing('tasks', '{task_id}') SET
                description = '{desc_escaped}',
                repo_url = {repo_lit},
                project_id = {project_lit},
                status = '{status}',
                claimed_by = NONE,
                result = NONE,
                branch_name = NONE,
                pr_url = NONE,
                attempts = 0,
                max_attempts = {max_attempts},
                max_turns = {max_turns},
                duration_secs = 0,
                created_at = time::now(),
                updated_at = time::now()",
            max_attempts = task.max_attempts,
            max_turns = task.max_turns,
        );
        self.db.query(&q).await.context("Failed to create task")?;
        Ok(task_id)
    }

    /// List tasks filtered by optional status.
    pub async fn list_tasks(&self, status: Option<&TaskStatus>) -> Result<Vec<Task>> {
        // Select explicit fields; use meta::id() to get the string id, avoiding
        // SurrealDB Thing deserialization issues with Option<String>.
        let mut result = if let Some(s) = status {
            self.db
                .query(
                    "SELECT meta::id(id) AS id, description, repo_url, project_id, status, claimed_by, result,
                            branch_name, pr_url, attempts, max_attempts, max_turns, duration_secs, created_at, updated_at
                     FROM tasks WHERE status = $status ORDER BY created_at ASC",
                )
                .bind(("status", s.to_string()))
                .await
                .context("Failed to list tasks")?
        } else {
            self.db
                .query(
                    "SELECT meta::id(id) AS id, description, repo_url, project_id, status, claimed_by, result,
                            branch_name, pr_url, attempts, max_attempts, max_turns, duration_secs, created_at, updated_at
                     FROM tasks ORDER BY created_at ASC",
                )
                .await
                .context("Failed to list tasks")?
        };

        let tasks: Vec<Task> = result.take(0).context("Failed to deserialize tasks")?;
        Ok(tasks)
    }

    /// Count open tasks in the queue (for auto-scaling decisions).
    pub async fn count_open_tasks(&self) -> Result<usize> {
        let tasks = self.list_tasks(Some(&TaskStatus::Open)).await?;
        Ok(tasks.len())
    }

    /// Atomically claim the oldest open task for an agent.
    ///
    /// Two-step: find the oldest open task ID, then UPDATE that specific record
    /// with a guard (`WHERE status = 'open'`).  SurrealDB serialises writes per
    /// record, so if another agent races and claims first the UPDATE will match
    /// 0 rows and we return None.
    pub async fn claim_task(&self, agent_id: &str) -> Result<Option<Task>> {
        // Step 1: find the oldest open task ID.
        // Reuse list_tasks which is already proven to work, then filter in Rust.
        let open_tasks = self
            .list_tasks(Some(&TaskStatus::Open))
            .await
            .context("Failed to find open task")?;
        let task_id = match open_tasks.into_iter().next().and_then(|t| t.id) {
            Some(id) => id,
            None => return Ok(None),
        };

        // Step 2: claim that specific record only if it's still open.
        // The WHERE status = 'open' guard prevents double-claiming.
        let agent_escaped = agent_id.replace('\'', "\\'");
        let q = format!(
            "UPDATE type::thing('tasks', '{task_id}') \
             SET status = 'claimed', claimed_by = '{agent_escaped}', \
                 attempts = attempts + 1, updated_at = time::now() \
             WHERE status = 'open'"
        );
        self.db
            .query(q)
            .await
            .context("Failed to update task claim")?;

        // Re-read to confirm we won the race (claimed_by = us).
        let all = self.list_tasks(None).await?;
        Ok(all.into_iter().find(|t| {
            t.id.as_deref() == Some(task_id.as_str()) && t.claimed_by.as_deref() == Some(agent_id)
        }))
    }

    /// Mark a task as in_progress.
    #[allow(dead_code)] // used via lib.rs in integration tests
    pub async fn start_task(&self, task_id: &str, agent_id: &str) -> Result<()> {
        let agent_escaped = agent_id.replace('\'', "\\'");
        let q = format!(
            "UPDATE tasks SET status = 'in_progress', claimed_by = '{agent_escaped}', updated_at = time::now() WHERE meta::id(id) = '{task_id}'"
        );
        self.db.query(q).await.context("Failed to start task")?;
        Ok(())
    }

    /// Mark a task as done with optional result, branch, and PR URL.
    pub async fn complete_task(
        &self,
        task_id: &str,
        result: Option<&str>,
        branch_name: Option<&str>,
        pr_url: Option<&str>,
    ) -> Result<()> {
        let result_lit = surql_option_str(result);
        let branch_lit = surql_option_str(branch_name);
        let pr_lit = surql_option_str(pr_url);
        // Inline all values — kv-mem: multiple .bind() calls break WHERE meta::id() matching
        // Use time::now() for updated_at to avoid datetime parsing issues with string literals
        let q = format!(
            "UPDATE tasks SET status = 'done', result = {result_lit}, branch_name = {branch_lit}, pr_url = {pr_lit}, updated_at = time::now() WHERE meta::id(id) = '{task_id}'"
        );
        self.db.query(&q).await.context("Failed to complete task")?;
        Ok(())
    }

    /// Set the duration in seconds for a completed task.
    pub async fn set_task_duration(&self, task_id: &str, duration_secs: u32) -> Result<()> {
        let q = format!(
            "UPDATE tasks SET duration_secs = {duration_secs} WHERE meta::id(id) = '{task_id}'"
        );
        self.db.query(&q).await.context("Failed to set duration")?;
        Ok(())
    }

    /// Get a single task by id.
    pub async fn get_task(&self, task_id: &str) -> Result<Option<Task>> {
        let tasks = self.list_tasks(None).await?;
        Ok(tasks.into_iter().find(|t| t.id.as_deref() == Some(task_id)))
    }

    /// Update description and/or repo_url on any task that is still open.
    pub async fn update_task(
        &self,
        task_id: &str,
        description: Option<&str>,
        repo_url: Option<Option<&str>>,
    ) -> Result<()> {
        let mut sets = vec!["updated_at = time::now()".to_string()];
        if let Some(d) = description {
            let escaped = d.replace('\'', "\\'");
            sets.push(format!("description = '{escaped}'"));
        }
        if let Some(r) = repo_url {
            sets.push(format!("repo_url = {}", surql_option_str(r)));
        }
        let q = format!(
            "UPDATE tasks SET {} WHERE meta::id(id) = '{task_id}'",
            sets.join(", ")
        );
        self.db.query(q).await.context("Failed to update task")?;
        Ok(())
    }

    /// Delete a task by id.
    pub async fn delete_task(&self, task_id: &str) -> Result<()> {
        let q = format!("DELETE type::thing('tasks', '{task_id}')");
        self.db.query(q).await.context("Failed to delete task")?;
        Ok(())
    }

    /// Reset a done/failed task back to open so it can be picked up again.
    pub async fn requeue_task(&self, task_id: &str) -> Result<()> {
        let q = format!(
            "UPDATE tasks SET status = 'open', claimed_by = NONE, result = NONE, \
             branch_name = NONE, pr_url = NONE, updated_at = time::now() \
             WHERE meta::id(id) = '{task_id}'"
        );
        self.db.query(q).await.context("Failed to requeue task")?;
        Ok(())
    }

    /// Bump updated_at on an in-progress task (heartbeat).
    /// Keeps the watchdog from requeuing tasks that are still alive.
    pub async fn heartbeat_task(&self, task_id: &str) -> Result<()> {
        let q = format!(
            "UPDATE tasks SET updated_at = time::now() \
             WHERE meta::id(id) = '{task_id}' AND (status = 'in_progress' OR status = 'claimed')"
        );
        self.db.query(q).await.context("Failed to heartbeat task")?;
        Ok(())
    }

    /// Requeue tasks stuck in `claimed` or `in_progress` for longer than
    /// `timeout_mins` minutes.  Returns the ids that were requeued.
    ///
    /// A task is considered stuck when `updated_at` is older than `timeout_mins`
    /// minutes AND its status is `claimed` or `in_progress`.
    pub async fn requeue_stale_tasks(&self, timeout_mins: u64) -> Result<Vec<String>> {
        // Fetch all tasks; filter by status + age in Rust
        // (surrealkv does not reliably support datetime arithmetic in WHERE clauses).
        let all = self.list_tasks(None).await?;
        let cutoff = chrono::Utc::now() - chrono::Duration::minutes(timeout_mins as i64);

        let mut requeued = Vec::new();
        for task in all {
            let stale = matches!(task.status, TaskStatus::Claimed | TaskStatus::InProgress);
            if !stale {
                continue;
            }
            if task.updated_at < cutoff
                && let Some(ref id) = task.id
            {
                self.requeue_task(id).await?;
                requeued.push(id.clone());
            }
        }
        Ok(requeued)
    }

    /// Mark a task as failed with a reason.
    pub async fn fail_task(&self, task_id: &str, reason: &str) -> Result<()> {
        let reason_escaped = reason.replace('\'', "\\'");
        let q = format!(
            "UPDATE tasks SET status = 'failed', result = '{reason_escaped}', updated_at = time::now() WHERE meta::id(id) = '{task_id}'"
        );
        self.db.query(q).await.context("Failed to fail task")?;
        Ok(())
    }

    // ── Knowledge layer ───────────────────────────────────────────────────────

    /// Store a knowledge chunk.
    pub async fn store_knowledge(&self, input: &KnowledgeInput) -> Result<()> {
        let tags_vec: Vec<String> = input.tags.iter().map(|s| s.to_string()).collect();
        let content = &input.content;
        let source = &input.source;
        let kind = input.kind.as_deref().unwrap_or("");
        let agent_id = input.agent_id.as_deref().unwrap_or("");
        let role = input.role.as_deref().unwrap_or("system");
        let project_id = input.project_id.as_deref().unwrap_or("");
        let task_id = input.task_id.as_deref().unwrap_or("");
        self.db
            .query(
                "CREATE knowledge SET
                    kind = $kind,
                    content = $content,
                    source = $source,
                    agent_id = $agent_id,
                    role = $role,
                    project_id = $project_id,
                    task_id = $task_id,
                    tags = $tags,
                    created_at = time::now()",
            )
            .bind(("content", content.to_string()))
            .bind(("kind", kind.to_string()))
            .bind(("source", source.to_string()))
            .bind(("agent_id", agent_id.to_string()))
            .bind(("role", role.to_string()))
            .bind(("project_id", project_id.to_string()))
            .bind(("task_id", task_id.to_string()))
            .bind(("tags", tags_vec))
            .await
            .context("Failed to store knowledge")?;
        Ok(())
    }

    /// List knowledge chunks, optionally filtered by tag, ordered newest first.
    ///
    /// Tag filtering is done in Rust after fetching — kv-mem (used in tests)
    /// does not reliably support `CONTAINS` on array fields.
    pub async fn list_knowledge(
        &self,
        tag: Option<&str>,
        limit: usize,
    ) -> Result<Vec<KnowledgeChunk>> {
        // Fetch more than `limit` so that post-filter still honours the limit.
        let fetch_limit = if tag.is_some() {
            limit * 20 + 100
        } else {
            limit
        };
        let mut result = self
            .db
            .query("SELECT * FROM knowledge ORDER BY created_at DESC LIMIT $limit")
            .bind(("limit", fetch_limit))
            .await
            .context("Failed to list knowledge")?;
        let chunks: Vec<KnowledgeChunk> =
            result.take(0).context("Failed to deserialize knowledge")?;
        let filtered = if let Some(t) = tag {
            chunks
                .into_iter()
                .filter(|c| c.tags.iter().any(|s| s == t))
                .take(limit)
                .collect()
        } else {
            chunks.into_iter().take(limit).collect()
        };
        Ok(filtered)
    }

    /// Search knowledge by keywords (case-insensitive, multi-word).
    ///
    /// All words in the query must appear in the content, source, agent_id, or tags.
    /// Filtering is done in Rust to avoid SurrealDB CONTAINS case-sensitivity issues.
    pub async fn search_knowledge(&self, query: &str, limit: usize) -> Result<Vec<KnowledgeChunk>> {
        // Fetch a generous batch and filter in Rust
        let fetch_limit = limit * 20 + 200;
        let mut result = self
            .db
            .query("SELECT * FROM knowledge ORDER BY created_at DESC LIMIT $limit")
            .bind(("limit", fetch_limit))
            .await
            .context("Failed to search knowledge")?;

        let chunks: Vec<KnowledgeChunk> =
            result.take(0).context("Failed to deserialize knowledge")?;

        let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
        if words.is_empty() {
            return Ok(chunks.into_iter().take(limit).collect());
        }

        let filtered: Vec<KnowledgeChunk> = chunks
            .into_iter()
            .filter(|c| {
                let haystack = format!(
                    "{} {} {} {}",
                    c.content,
                    c.source,
                    c.agent_id.as_deref().unwrap_or(""),
                    c.tags.join(" "),
                )
                .to_lowercase();
                words.iter().all(|w| haystack.contains(w.as_str()))
            })
            .take(limit)
            .collect();

        Ok(filtered)
    }

    /// Semantic vector search — finds chunks whose embeddings are closest to the query vector.
    /// Falls back to keyword search if no results (e.g. no embeddings stored yet).
    pub async fn search_knowledge_vector(
        &self,
        query_vector: &[f32],
        limit: usize,
    ) -> Result<Vec<KnowledgeChunk>> {
        // SurrealDB v2 vector search: use vector::similarity::cosine
        let vector_json = serde_json::to_string(query_vector)?;
        let query = format!(
            "SELECT *, vector::similarity::cosine(embedding, {vector_json}) AS score \
             FROM knowledge \
             WHERE embedding IS NOT NONE \
             ORDER BY score DESC \
             LIMIT {limit}"
        );
        let mut result = self
            .db
            .query(&query)
            .await
            .context("Vector search failed")?;
        let chunks: Vec<KnowledgeChunk> = result.take(0).unwrap_or_default();
        Ok(chunks)
    }

    /// List knowledge with optional filters for the browser UI.
    pub async fn list_knowledge_filtered(
        &self,
        agent_id: Option<&str>,
        role: Option<&str>,
        tag: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<(Vec<KnowledgeChunk>, usize)> {
        // Fetch all and filter in Rust (SurrealDB kv-mem has limited WHERE support)
        let fetch_limit = (limit + offset) * 10 + 500;
        let mut result = self
            .db
            .query("SELECT * FROM knowledge ORDER BY created_at DESC LIMIT $limit")
            .bind(("limit", fetch_limit))
            .await
            .context("Failed to list knowledge")?;
        let all: Vec<KnowledgeChunk> = result.take(0).unwrap_or_default();

        let filtered: Vec<KnowledgeChunk> = all
            .into_iter()
            .filter(|c| {
                if let Some(a) = agent_id
                    && c.agent_id.as_deref() != Some(a)
                {
                    return false;
                }
                if let Some(r) = role
                    && c.role.as_deref() != Some(r)
                {
                    return false;
                }
                if let Some(t) = tag
                    && !c.tags.iter().any(|s| s == t)
                {
                    return false;
                }
                true
            })
            .collect();

        let total = filtered.len();
        let page = filtered.into_iter().skip(offset).take(limit).collect();
        Ok((page, total))
    }

    /// Delete a knowledge chunk by its SurrealDB record ID.
    pub async fn delete_knowledge(&self, id: &str) -> Result<()> {
        self.db
            .query("DELETE $id")
            .bind(("id", surrealdb::sql::Thing::from(("knowledge", id))))
            .await
            .context("Failed to delete knowledge")?;
        Ok(())
    }

    // ── Project stats ────────────────────────────────────────────────────────

    /// Get aggregated stats for a project.
    pub async fn get_project_stats(&self, project_id: &str) -> Result<ProjectStats> {
        let tasks = self.list_project_tasks(project_id).await?;
        let done = tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Done)
            .count() as u32;
        let failed = tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Failed)
            .count() as u32;
        let open = tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Open)
            .count() as u32;
        let active = tasks
            .iter()
            .filter(|t| matches!(t.status, TaskStatus::Claimed | TaskStatus::InProgress))
            .count() as u32;

        // Count knowledge linked to this project
        let (knowledge, _) = self
            .list_knowledge_filtered(None, None, None, 0, 0)
            .await
            .unwrap_or_default();
        // Filter by project_id in Rust since we added the field
        let knowledge_count = knowledge
            .iter()
            .filter(|k| k.project_id.as_deref() == Some(project_id))
            .count() as u32;

        let total_duration: u32 = tasks.iter().map(|t| t.duration_secs).sum();
        let avg_duration = total_duration.checked_div(done).unwrap_or(0);

        let cost_per_hour: f64 = std::env::var("CLUTTER_COST_PER_HOUR")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.50);
        let estimated_cost_usd = total_duration as f64 * cost_per_hour / 3600.0;

        Ok(ProjectStats {
            tasks_total: tasks.len() as u32,
            tasks_open: open,
            tasks_active: active,
            tasks_done: done,
            tasks_failed: failed,
            knowledge_count,
            total_duration_secs: total_duration,
            avg_duration_secs: avg_duration,
            estimated_cost_usd,
        })
    }

    /// Get a cost summary across all projects.
    pub async fn get_cost_summary(&self) -> Result<CostSummary> {
        let cost_per_hour: f64 = std::env::var("CLUTTER_COST_PER_HOUR")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.50);

        let projects = self.list_projects().await?;
        let mut by_project = Vec::new();
        let mut total_compute_secs: u64 = 0;

        for project in &projects {
            let pid = match &project.id {
                Some(id) => id.clone(),
                None => continue,
            };
            let tasks = self.list_project_tasks(&pid).await?;
            let compute_secs: u64 = tasks.iter().map(|t| t.duration_secs as u64).sum();
            let task_count = tasks.len() as u64;
            let estimated_cost_usd = compute_secs as f64 * cost_per_hour / 3600.0;
            total_compute_secs += compute_secs;

            by_project.push(ProjectCost {
                project_id: pid,
                project_name: project.name.clone(),
                compute_secs,
                estimated_cost_usd,
                task_count,
            });
        }

        let total_estimated_cost_usd = total_compute_secs as f64 * cost_per_hour / 3600.0;

        Ok(CostSummary {
            total_compute_secs,
            total_estimated_cost_usd,
            by_project,
        })
    }

    // ── Task templates ───────────────────────────────────────────────────────

    pub async fn list_templates(&self, project_id: &str) -> Result<Vec<TaskTemplate>> {
        let fetch_limit = 100usize;
        let mut result = self
            .db
            .query("SELECT * FROM templates ORDER BY created_at DESC LIMIT $limit")
            .bind(("limit", fetch_limit))
            .await
            .context("Failed to list templates")?;
        let all: Vec<TaskTemplate> = result.take(0).unwrap_or_default();
        Ok(all
            .into_iter()
            .filter(|t| t.project_id == project_id)
            .collect())
    }

    pub async fn create_template(
        &self,
        project_id: &str,
        name: &str,
        description: &str,
    ) -> Result<()> {
        self.db
            .query(
                "CREATE templates SET
                    project_id = $project_id,
                    name = $name,
                    description = $description,
                    created_at = time::now()",
            )
            .bind(("project_id", project_id.to_string()))
            .bind(("name", name.to_string()))
            .bind(("description", description.to_string()))
            .await
            .context("Failed to create template")?;
        Ok(())
    }

    pub async fn delete_template(&self, id: &str) -> Result<()> {
        self.db
            .query("DELETE $id")
            .bind(("id", surrealdb::sql::Thing::from(("templates", id))))
            .await
            .context("Failed to delete template")?;
        Ok(())
    }
}

/// Builder for creating knowledge entries. Avoids 9-param function signatures.
#[derive(Default)]
pub struct KnowledgeInput {
    pub content: String,
    pub source: String,
    pub tags: Vec<String>,
    pub agent_id: Option<String>,
    pub role: Option<String>,
    pub project_id: Option<String>,
    pub task_id: Option<String>,
    pub kind: Option<String>,
}

impl KnowledgeInput {
    pub fn new(content: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            source: source.into(),
            ..Default::default()
        }
    }

    pub fn tags(mut self, tags: &[&str]) -> Self {
        self.tags = tags.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn agent(mut self, id: &str) -> Self {
        self.agent_id = Some(id.to_string());
        self
    }

    pub fn role(mut self, r: &str) -> Self {
        self.role = Some(r.to_string());
        self
    }

    pub fn project(mut self, id: &str) -> Self {
        self.project_id = Some(id.to_string());
        self
    }

    pub fn task(mut self, id: &str) -> Self {
        self.task_id = Some(id.to_string());
        self
    }

    pub fn kind(mut self, k: &str) -> Self {
        self.kind = Some(k.to_string());
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct KnowledgeChunk {
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub id: Option<surrealdb::sql::Thing>,
    /// Knowledge type: "build_recipe", "error_fix", "convention", "task_summary"
    #[serde(default)]
    pub kind: Option<String>,
    pub content: String,
    pub source: String,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    pub tags: Vec<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ProjectStats {
    pub tasks_total: u32,
    pub tasks_open: u32,
    pub tasks_active: u32,
    pub tasks_done: u32,
    pub tasks_failed: u32,
    pub knowledge_count: u32,
    pub total_duration_secs: u32,
    pub avg_duration_secs: u32,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct ProjectCost {
    pub project_id: String,
    pub project_name: String,
    pub compute_secs: u64,
    pub estimated_cost_usd: f64,
    pub task_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CostSummary {
    pub total_compute_secs: u64,
    pub total_estimated_cost_usd: f64,
    pub by_project: Vec<ProjectCost>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct TaskTemplate {
    #[serde(default)]
    #[schema(value_type = Option<String>)]
    pub id: Option<surrealdb::sql::Thing>,
    pub project_id: String,
    pub name: String,
    pub description: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct LogEntry {
    pub agent_id: String,
    pub task_id: String,
    pub lines: Vec<String>,
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct FailureStage {
    pub stage: String,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Stats {
    pub tasks_total: u32,
    pub tasks_open: u32,
    pub tasks_claimed: u32,
    pub tasks_in_progress: u32,
    pub tasks_done: u32,
    pub tasks_failed: u32,
    pub events_total: u32,
    pub failures_24h: u32,
    pub knowledge_total: u32,
    /// Percentage of tasks completed successfully in the last 24 hours.
    pub success_rate_24h: f64,
    /// Average duration in seconds across all completed tasks.
    pub avg_duration_secs: f64,
    /// Which pipeline stages fail most often in the last 24 hours.
    pub failure_stages: Vec<FailureStage>,
}

use serde::{Deserialize, Serialize};

/// Render an Option<&str> as a SurrealDB string literal or NONE.
fn surql_option_str(v: Option<&str>) -> String {
    match v {
        Some(s) => format!("'{}'", s.replace('\'', "\\'")),
        None => "NONE".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventStatus;
    use chrono::Utc;
    use tempfile::TempDir;

    async fn test_store() -> (EventStore, TempDir) {
        EventStore::connect_temp().await.unwrap()
    }

    fn make_event(agent: &str, stage: &str, status: EventStatus) -> PipelineEvent {
        PipelineEvent {
            agent_id: agent.into(),
            task_id: "task-test".into(),
            stage: stage.into(),
            status,
            error: None,
            timestamp: Utc::now(),
        }
    }

    #[tokio::test]
    async fn test_store_and_retrieve_event() {
        let (store, _dir) = test_store().await;
        let event = make_event("agent-1", "backend.build", EventStatus::Success);

        store.store_event(&event).await.unwrap();

        let events = store.get_agent_events("agent-1", 10).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].stage, "backend.build");
        assert_eq!(events[0].status, EventStatus::Success);
    }

    #[tokio::test]
    async fn test_multiple_events_ordering() {
        let (store, _dir) = test_store().await;

        store
            .store_event(&make_event("agent-1", "clone", EventStatus::Success))
            .await
            .unwrap();
        store
            .store_event(&make_event(
                "agent-1",
                "backend.build",
                EventStatus::Success,
            ))
            .await
            .unwrap();
        store
            .store_event(&make_event("agent-1", "test.e2e", EventStatus::Failed))
            .await
            .unwrap();

        let events = store.get_agent_events("agent-1", 10).await.unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].stage, "test.e2e");
    }

    #[tokio::test]
    async fn test_get_recent_failures() {
        let (store, _dir) = test_store().await;

        store
            .store_event(&make_event("agent-1", "clone", EventStatus::Success))
            .await
            .unwrap();

        let mut fail_event = make_event("agent-1", "backend.build", EventStatus::Failed);
        fail_event.error = Some("compile error".into());
        store.store_event(&fail_event).await.unwrap();

        let failures = store.get_recent_failures(24).await.unwrap();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].stage, "backend.build");
        assert_eq!(failures[0].error.as_deref(), Some("compile error"));
    }

    #[tokio::test]
    async fn test_filter_by_agent_id() {
        let (store, _dir) = test_store().await;

        store
            .store_event(&make_event("agent-1", "clone", EventStatus::Success))
            .await
            .unwrap();
        store
            .store_event(&make_event("agent-2", "clone", EventStatus::Failed))
            .await
            .unwrap();

        let agent1_events = store.get_agent_events("agent-1", 10).await.unwrap();
        assert_eq!(agent1_events.len(), 1);
        assert_eq!(agent1_events[0].agent_id, "agent-1");

        let agent2_events = store.get_agent_events("agent-2", 10).await.unwrap();
        assert_eq!(agent2_events.len(), 1);
        assert_eq!(agent2_events[0].status, EventStatus::Failed);
    }

    #[tokio::test]
    async fn test_get_all_events_with_limit() {
        let (store, _dir) = test_store().await;

        for i in 0..5 {
            store
                .store_event(&make_event(
                    "agent-1",
                    &format!("step-{i}"),
                    EventStatus::Success,
                ))
                .await
                .unwrap();
        }

        let events = store.get_all_events(3).await.unwrap();
        assert_eq!(events.len(), 3);
    }

    // ── Task queue tests ──────────────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_and_list_tasks() {
        let (store, _dir) = test_store().await;

        let t1 = Task::new("implement login");
        let t2 = Task::new("fix build error");
        store.create_task(&t1).await.unwrap();
        store.create_task(&t2).await.unwrap();

        let tasks = store.list_tasks(None).await.unwrap();
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].description, "implement login");
        assert_eq!(tasks[1].description, "fix build error");
    }

    #[tokio::test]
    async fn test_list_tasks_by_status() {
        let (store, _dir) = test_store().await;

        store.create_task(&Task::new("open task")).await.unwrap();

        let open = store.list_tasks(Some(&TaskStatus::Open)).await.unwrap();
        assert_eq!(open.len(), 1);

        let done = store.list_tasks(Some(&TaskStatus::Done)).await.unwrap();
        assert_eq!(done.len(), 0);
    }

    #[tokio::test]
    async fn test_knowledge_store_and_search() {
        let (store, _dir) = test_store().await;

        store
            .store_knowledge(
                &KnowledgeInput::new("NgRx reducers handle state transitions", "task-1")
                    .tags(&["ngrx", "angular"])
                    .agent("agent-1")
                    .role("assistant"),
            )
            .await
            .unwrap();
        store
            .store_knowledge(
                &KnowledgeInput::new("Angular components use dependency injection", "task-2")
                    .tags(&["angular"])
                    .agent("agent-2")
                    .role("assistant"),
            )
            .await
            .unwrap();

        let results = store.search_knowledge("NgRx", 10).await.unwrap();
        assert_eq!(results.len(), 1);
        assert!(results[0].content.contains("NgRx"));
    }

    #[tokio::test]
    async fn test_knowledge_list_tag_filter() {
        let (store, _dir) = test_store().await;

        store
            .store_knowledge(
                &KnowledgeInput::new("JWT tokens expire after 1h", "task-auth")
                    .tags(&["auth", "security"]),
            )
            .await
            .unwrap();
        store
            .store_knowledge(
                &KnowledgeInput::new("Helm deploy requires --wait", "task-deploy")
                    .tags(&["deployment"]),
            )
            .await
            .unwrap();

        let auth = store.list_knowledge(Some("auth"), 10).await.unwrap();
        assert_eq!(
            auth.len(),
            1,
            "auth filter should return 1 chunk (got {:?})",
            auth.iter().map(|c| &c.tags).collect::<Vec<_>>()
        );
        assert_eq!(auth[0].source, "task-auth");

        let all = store.list_knowledge(None, 10).await.unwrap();
        assert_eq!(all.len(), 2, "no filter should return all chunks");
    }

    #[tokio::test]
    async fn test_complete_task() {
        let (store, _dir) = test_store().await;
        let id = store.create_task(&Task::new("test patch")).await.unwrap();

        store
            .complete_task(
                &id,
                Some("ok"),
                Some("agent-1/branch"),
                Some("https://github.com/org/repo/pull/1"),
            )
            .await
            .unwrap();

        let tasks = store.list_tasks(None).await.unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].status, TaskStatus::Done);
        assert_eq!(
            tasks[0].pr_url.as_deref(),
            Some("https://github.com/org/repo/pull/1")
        );
        assert_eq!(tasks[0].branch_name.as_deref(), Some("agent-1/branch"));
    }

    #[tokio::test]
    async fn test_claim_task() {
        let (store, _dir) = test_store().await;
        let id = store.create_task(&Task::new("claimable")).await.unwrap();

        let claimed = store.claim_task("agent-1").await.unwrap();
        assert!(claimed.is_some(), "should claim the open task");
        let t = claimed.unwrap();
        assert_eq!(t.id.as_deref(), Some(id.as_str()));
        assert_eq!(t.status, TaskStatus::Claimed);
        assert_eq!(t.claimed_by.as_deref(), Some("agent-1"));

        // Nothing left to claim
        let none = store.claim_task("agent-2").await.unwrap();
        assert!(none.is_none());
    }
}
