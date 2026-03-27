use anyhow::{Context, Result};
use bollard::container::{
    Config, CreateContainerOptions, RemoveContainerOptions, StartContainerOptions,
};
use bollard::Docker;
use futures_util::TryStreamExt;
use tracing::info;

use crate::state::AgentState;

pub struct AgentContainer {
    docker: Docker,
    container_id: String,
    container_name: String,
}

impl AgentContainer {
    /// Create and start an agent container.
    ///
    /// - `image`: Docker image name (e.g., "clutter-agent:latest")
    /// - `repo_url`: Git URL the agent will clone
    /// - `name`: Container name for identification
    pub async fn start(image: &str, repo_url: &str, name: &str, volumes: &[String], extra_env: &[String]) -> Result<Self> {
        let docker =
            Docker::connect_with_local_defaults().context("Failed to connect to Docker daemon")?;

        // Verify the image exists locally
        docker
            .inspect_image(image)
            .await
            .context(format!("Image '{}' not found. Build it first.", image))?;

        // Parse volume mounts: "host:container" or "host:container:ro"
        let mut binds: Vec<String> = volumes.to_vec();

        let home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_string());

        // Mount the host's Claude Code auth so the agent reuses the local session.
        // No ANTHROPIC_API_KEY env var needed.
        let claude_dir = format!("{home}/.claude");
        if std::path::Path::new(&claude_dir).exists() {
            binds.push(format!("{claude_dir}:/root/.claude:ro"));
        }

        // Mount kubeconfig so helm/kubectl inside the agent hits the host cluster.
        let kube_config = format!("{home}/.kube/config");
        if std::path::Path::new(&kube_config).exists() {
            binds.push(format!("{kube_config}:/root/.kube/config:ro"));
        }

        // Mount Docker socket so the agent can build images for the cluster.
        binds.push("/var/run/docker.sock:/var/run/docker.sock".to_string());

        let mut env = vec![format!("REPO_URL={}", repo_url)];
        env.extend(extra_env.iter().cloned());

        let config = Config {
            image: Some(image.to_string()),
            env: Some(env),
            host_config: Some(bollard::models::HostConfig {
                binds: Some(binds),
                group_add: Some(vec!["docker".to_string()]),
                ..Default::default()
            }),
            ..Default::default()
        };

        let options = CreateContainerOptions {
            name,
            ..Default::default()
        };

        let response = docker
            .create_container(Some(options), config)
            .await
            .context("Failed to create agent container")?;

        let container_id = response.id;
        info!(container_id = %container_id, name = %name, "Container created");

        docker
            .start_container(&container_id, None::<StartContainerOptions<String>>)
            .await
            .context("Failed to start agent container")?;

        info!(container_id = %container_id, "Container started");

        Ok(Self {
            docker,
            container_id,
            container_name: name.to_string(),
        })
    }

    /// Read state.json from the running container via `docker cp`.
    pub async fn read_state(&self) -> Result<Option<AgentState>> {
        let stream = self.docker.download_from_container(
            &self.container_id,
            Some(bollard::container::DownloadFromContainerOptions {
                path: "/workspace/state.json",
            }),
        );

        let chunks: Result<Vec<_>, _> = stream.try_collect().await;
        let chunks = match chunks {
            Ok(c) => c,
            Err(_) => return Ok(None), // File doesn't exist yet
        };

        let data: Vec<u8> = chunks.into_iter().flat_map(|b| b.to_vec()).collect();
        let mut archive = tar::Archive::new(data.as_slice());
        for entry in archive.entries()? {
            let mut entry = entry?;
            let mut content = String::new();
            std::io::Read::read_to_string(&mut entry, &mut content)?;
            let state: AgentState =
                serde_json::from_str(&content).context("Failed to parse state.json")?;
            return Ok(Some(state));
        }
        Ok(None)
    }

    /// Check if the container is still running.
    pub async fn is_running(&self) -> Result<bool> {
        let info = self
            .docker
            .inspect_container(&self.container_id, None)
            .await
            .context("Failed to inspect container")?;

        Ok(info
            .state
            .and_then(|s| s.running)
            .unwrap_or(false))
    }

    /// Stop and remove the container.
    pub async fn cleanup(&self) -> Result<()> {
        // Stop if running
        if self.is_running().await.unwrap_or(false) {
            self.docker
                .stop_container(&self.container_id, None)
                .await
                .ok(); // Ignore error if already stopped
        }

        self.docker
            .remove_container(
                &self.container_id,
                Some(RemoveContainerOptions {
                    force: true,
                    ..Default::default()
                }),
            )
            .await
            .context("Failed to remove container")?;

        info!(name = %self.container_name, "Container removed");
        Ok(())
    }

    pub fn name(&self) -> &str {
        &self.container_name
    }

    pub fn id(&self) -> &str {
        &self.container_id
    }
}
