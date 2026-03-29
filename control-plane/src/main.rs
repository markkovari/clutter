use anyhow::Result;
use clap::{Parser, Subcommand};

mod commands;

#[derive(Parser)]
#[command(name = "clutter", about = "Parallel Agent Orchestration Control Plane")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run a single agent container and monitor its progress (Phase 1/2)
    Run {
        /// Docker image to use for the agent container
        #[arg(long, default_value = "clutter-agent:latest")]
        image: String,

        /// Git repository URL for the agent to clone
        #[arg(long)]
        repo: String,

        /// Container name
        #[arg(long, default_value = "clutter-agent-1")]
        name: String,

        /// Poll interval in seconds
        #[arg(long, default_value = "2")]
        poll_interval: u64,

        /// Volume mounts (host:container format, can be repeated)
        #[arg(long, short = 'v')]
        volume: Vec<String>,

        /// NATS server URL (enables event streaming)
        #[arg(long, env = "NATS_URL")]
        nats_url: Option<String>,

        /// SurrealDB URL (enables event persistence)
        #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
        surreal_url: String,

        /// SurrealDB user
        #[arg(long, env = "SURREAL_USER", default_value = "root")]
        surreal_user: String,

        /// SurrealDB password
        #[arg(long, env = "SURREAL_PASS", default_value = "root")]
        surreal_pass: String,
    },

    /// Phase 3: Run multiple agents pulling from a shared task queue
    Swarm {
        /// Docker image for agent containers
        #[arg(long, default_value = "clutter-agent:latest")]
        image: String,

        /// Git repository URL agents will clone
        #[arg(long)]
        repo: String,

        /// Number of parallel agents to run
        #[arg(long, default_value = "3")]
        agents: usize,

        /// Poll interval in seconds
        #[arg(long, default_value = "2")]
        poll_interval: u64,

        /// Shared volume mounts for build cache (host:container, repeatable)
        #[arg(long, short = 'v')]
        volume: Vec<String>,

        /// NATS server URL
        #[arg(long, env = "NATS_URL", default_value = "nats://localhost:4222")]
        nats_url: String,

        /// SurrealDB URL
        #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
        surreal_url: String,

        #[arg(long, env = "SURREAL_USER", default_value = "root")]
        surreal_user: String,

        #[arg(long, env = "SURREAL_PASS", default_value = "root")]
        surreal_pass: String,

        /// GitHub base branch for PRs (empty disables PR creation)
        #[arg(long, default_value = "main")]
        base_branch: String,

        /// Phase 4: CPU usage ceiling (0–100). Swarm won't spawn agents above this.
        #[arg(long, default_value = "80")]
        max_cpu_pct: u64,

        /// Container backend: "docker" (default) or "k8s"
        #[arg(long, default_value = "docker", env = "AGENT_BACKEND")]
        backend: String,

        /// Minutes before a claimed/in_progress task is considered stuck and requeued (0 = disabled)
        #[arg(long, default_value = "60", env = "TASK_TIMEOUT_MINS")]
        task_timeout_mins: u64,
    },

    /// Query stored events (Phase 2)
    Query {
        #[command(subcommand)]
        query: QueryCommands,

        #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
        surreal_url: String,

        #[arg(long, env = "SURREAL_USER", default_value = "root")]
        surreal_user: String,

        #[arg(long, env = "SURREAL_PASS", default_value = "root")]
        surreal_pass: String,
    },

    /// Phase 3: Manage the task queue
    Tasks {
        #[command(subcommand)]
        task_cmd: TaskCommands,

        #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
        surreal_url: String,

        #[arg(long, env = "SURREAL_USER", default_value = "root")]
        surreal_user: String,

        #[arg(long, env = "SURREAL_PASS", default_value = "root")]
        surreal_pass: String,
    },

    /// Start the dashboard API server (optionally with an embedded agent pool)
    Serve {
        /// Port for the HTTP API
        #[arg(long, default_value = "3001")]
        port: u16,

        #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
        surreal_url: String,

        #[arg(long, env = "SURREAL_USER", default_value = "root")]
        surreal_user: String,

        #[arg(long, env = "SURREAL_PASS", default_value = "root")]
        surreal_pass: String,

        /// NATS URL to subscribe for live pipeline events (optional)
        #[arg(long, env = "NATS_URL")]
        nats_url: Option<String>,

        /// Number of parallel agent workers (fixed pool, no auto-scaling).
        /// Set to 0 to use auto-scaling instead (see --min-agents/--max-agents).
        #[arg(long, env = "AGENT_POOL_SIZE", default_value = "0")]
        agents: usize,

        /// Minimum agents for auto-scaler (0 = scale to zero when idle)
        #[arg(long, env = "MIN_AGENTS", default_value = "0")]
        min_agents: usize,

        /// Maximum agents for auto-scaler (0 = auto-scaling disabled)
        #[arg(long, env = "MAX_AGENTS", default_value = "0")]
        max_agents: usize,

        /// Docker image for agent containers (required when --agents > 0)
        #[arg(long, env = "AGENT_IMAGE", default_value = "clutter-agent:latest")]
        image: String,

        /// Shared volume mounts passed to every agent container (host:container, repeatable)
        #[arg(long, short = 'v')]
        volume: Vec<String>,

        /// Default repo URL for tasks that don't carry their own (optional)
        #[arg(long, env = "DEFAULT_REPO_URL", default_value = "")]
        default_repo: String,

        /// GitHub base branch for PRs
        #[arg(long, default_value = "main")]
        base_branch: String,

        /// CPU usage ceiling (0-100); agents pause above this threshold
        #[arg(long, default_value = "80")]
        max_cpu_pct: u64,

        /// Container backend: "docker" (default) or "k8s"
        #[arg(long, default_value = "docker", env = "AGENT_BACKEND")]
        backend: String,

        /// Minutes before a claimed/in_progress task is considered stuck and requeued (0 = disabled)
        #[arg(long, default_value = "60", env = "TASK_TIMEOUT_MINS")]
        task_timeout_mins: u64,

        /// Unique instance ID for multi-instance deployments (defaults to hostname)
        #[arg(long, env = "INSTANCE_ID")]
        instance_id: Option<String>,
    },

    /// Phase 3: Query the knowledge layer
    Knowledge {
        #[command(subcommand)]
        knowledge_cmd: KnowledgeCommands,

        #[arg(long, env = "SURREAL_URL", default_value = "ws://localhost:8000")]
        surreal_url: String,

        #[arg(long, env = "SURREAL_USER", default_value = "root")]
        surreal_user: String,

        #[arg(long, env = "SURREAL_PASS", default_value = "root")]
        surreal_pass: String,
    },
}

#[derive(Subcommand)]
enum QueryCommands {
    Status {
        #[arg(long, default_value = "agent-1")]
        agent: String,
        #[arg(long, default_value = "10")]
        limit: usize,
    },
    Failures {
        #[arg(long, default_value = "24")]
        hours: u64,
    },
    All {
        #[arg(long, default_value = "50")]
        limit: usize,
    },
}

#[derive(Subcommand)]
enum TaskCommands {
    /// Add a new task to the queue
    Add {
        /// Task description
        description: String,
    },
    /// List all tasks (optionally filter by status)
    List {
        /// Filter: open | claimed | in_progress | done | failed
        #[arg(long)]
        status: Option<String>,
    },
}

#[derive(Subcommand)]
enum KnowledgeCommands {
    /// Search the knowledge layer
    Search {
        query: String,
        #[arg(long, default_value = "5")]
        limit: usize,
    },
    /// Store a knowledge chunk manually
    Store {
        content: String,
        #[arg(long, default_value = "manual")]
        source: String,
        #[arg(long)]
        tag: Vec<String>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Run {
            image,
            repo,
            name,
            poll_interval,
            volume,
            nats_url,
            surreal_url,
            surreal_user,
            surreal_pass,
        } => {
            commands::run::execute(
                image,
                repo,
                name,
                poll_interval,
                volume,
                nats_url,
                surreal_url,
                surreal_user,
                surreal_pass,
            )
            .await
        }

        Commands::Swarm {
            image,
            repo,
            agents,
            poll_interval: _,
            volume,
            nats_url,
            surreal_url,
            surreal_user,
            surreal_pass,
            base_branch: _,
            max_cpu_pct,
            backend,
            task_timeout_mins,
        } => {
            commands::swarm::execute(
                image,
                repo,
                agents,
                volume,
                nats_url,
                surreal_url,
                surreal_user,
                surreal_pass,
                max_cpu_pct,
                backend,
                task_timeout_mins,
            )
            .await
        }

        Commands::Query {
            query,
            surreal_url,
            surreal_user,
            surreal_pass,
        } => {
            commands::query::execute(query, surreal_url, surreal_user, surreal_pass).await
        }

        Commands::Tasks {
            task_cmd,
            surreal_url,
            surreal_user,
            surreal_pass,
        } => {
            commands::tasks::execute(task_cmd, surreal_url, surreal_user, surreal_pass).await
        }

        Commands::Serve {
            port,
            surreal_url,
            surreal_user,
            surreal_pass,
            nats_url,
            agents,
            min_agents,
            max_agents,
            image,
            volume,
            default_repo,
            base_branch: _,
            max_cpu_pct,
            backend,
            task_timeout_mins,
            instance_id,
        } => {
            commands::serve::execute(
                port,
                surreal_url,
                surreal_user,
                surreal_pass,
                nats_url,
                agents,
                min_agents,
                max_agents,
                image,
                volume,
                default_repo,
                max_cpu_pct,
                backend,
                task_timeout_mins,
                instance_id,
            )
            .await
        }

        Commands::Knowledge {
            knowledge_cmd,
            surreal_url,
            surreal_user,
            surreal_pass,
        } => {
            commands::knowledge::execute(knowledge_cmd, surreal_url, surreal_user, surreal_pass)
                .await
        }
    }
}
