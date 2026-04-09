use anyhow::{Context, Result};
use bollard::Docker;
use bollard::container::{
    Config, CreateContainerOptions, RemoveContainerOptions, StartContainerOptions,
    WaitContainerOptions,
};
use futures_util::{StreamExt as _, TryStreamExt};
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
    pub async fn start(
        image: &str,
        repo_url: &str,
        name: &str,
        volumes: &[String],
        extra_env: &[String],
    ) -> Result<Self> {
        let docker =
            Docker::connect_with_local_defaults().context("Failed to connect to Docker daemon")?;

        // Verify the image exists locally
        docker
            .inspect_image(image)
            .await
            .context(format!("Image '{}' not found. Build it first.", image))?;

        // Parse volume mounts: "host:container" or "host:container:ro"
        let mut binds: Vec<String> = volumes.to_vec();

        let home = std::path::PathBuf::from(
            std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .unwrap_or_else(|_| "/root".to_string()),
        );

        // Helper: if host path exists, add a bind mount to the container.
        let mut try_mount = |host: std::path::PathBuf, container: &str, opts: &str| {
            if host.exists() {
                let host_str = host.to_string_lossy();
                binds.push(format!("{host_str}:{container}:{opts}"));
            }
        };

        // Mount Claude Code auth — the directory and the root config file.
        // rw is needed because Claude writes backups and session state.
        try_mount(home.join(".claude"), "/home/agent/.claude", "rw");
        try_mount(home.join(".claude.json"), "/home/agent/.claude.json", "rw");

        // Mount kubeconfig so helm/kubectl inside the agent hits the host cluster.
        try_mount(
            home.join(".kube").join("config"),
            "/home/agent/.kube/config",
            "ro",
        );

        // Mount gh CLI auth so the agent can create PRs.
        try_mount(
            home.join(".config").join("gh"),
            "/home/agent/.config/gh",
            "ro",
        );

        // Mount SSH keys so the agent can clone/push via SSH without any token.
        // git is configured (in the Dockerfile) to rewrite https → ssh for github.com.
        //
        // The host SSH config uses absolute paths like /Users/<user>/.ssh/<key>
        // which won't resolve inside the container (mounted at /home/agent/.ssh).
        // We mount the directory and generate a container-adapted SSH config.
        let ssh_dir = home.join(".ssh");
        if ssh_dir.exists() {
            binds.push(format!(
                "{}:/home/agent/.ssh-host:ro",
                ssh_dir.to_string_lossy()
            ));

            // Generate a container SSH config that rewrites key paths and strips
            // macOS-only directives that don't exist on Linux.
            let ssh_config_path = std::env::temp_dir().join(format!("clutter-ssh-{name}"));
            if let Ok(host_config) = std::fs::read_to_string(ssh_dir.join("config")) {
                let home_str = home.to_string_lossy();
                let container_config = rewrite_ssh_config(&host_config, &home_str);
                let _ = std::fs::write(&ssh_config_path, container_config);
                binds.push(format!(
                    "{}:/home/agent/.ssh/config:ro",
                    ssh_config_path.to_string_lossy()
                ));
            }

            // Mount known_hosts if it exists
            let known_hosts = ssh_dir.join("known_hosts");
            if known_hosts.exists() {
                binds.push(format!(
                    "{}:/home/agent/.ssh/known_hosts:ro",
                    known_hosts.to_string_lossy()
                ));
            }

            // Mount all key files individually (they're in the -host dir, config points there)
            // The generated config references /home/agent/.ssh-host/<keyname>
        }

        // Mount Docker socket so the agent can build images for the cluster.
        binds.push("/var/run/docker.sock:/var/run/docker.sock".to_string());

        // Shared dependency caches — named Docker volumes pre-created by docker-compose.
        // Parallel agents share downloaded crates/packages so only the first agent
        // pays the download cost.
        for (volume, container_path) in [
            ("clutter_cargo-cache", "/home/agent/.cargo/registry"),
            ("clutter_npm-cache", "/home/agent/.npm"),
        ] {
            // Only mount if the volume exists (avoids failures when running without compose).
            let exists = std::process::Command::new("docker")
                .args(["volume", "inspect", volume])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if exists {
                binds.push(format!("{volume}:{container_path}"));
            }
        }

        // Extract Claude OAuth credentials from macOS Keychain and mount as
        // .credentials.json so Claude can authenticate inside the container.
        if let Ok(output) = std::process::Command::new("security")
            .args([
                "find-generic-password",
                "-s",
                "Claude Code-credentials",
                "-w",
            ])
            .output()
            && output.status.success()
        {
            let creds = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !creds.is_empty() {
                let creds_path = std::env::temp_dir().join(format!("clutter-creds-{name}.json"));
                if std::fs::write(&creds_path, &creds).is_ok() {
                    binds.push(format!(
                        "{}:/home/agent/.claude/.credentials.json:ro",
                        creds_path.to_string_lossy()
                    ));
                }
            }
        }

        let mut env = vec![format!("REPO_URL={}", repo_url)];
        env.extend(extra_env.iter().cloned());

        // Extract GH_TOKEN from `gh auth token` so gh CLI works inside the container.
        // macOS stores the token in Keychain, not in config files, so mounting
        // ~/.config/gh alone is not enough.
        if !env.iter().any(|e| e.starts_with("GH_TOKEN="))
            && let Ok(output) = std::process::Command::new("gh")
                .args(["auth", "token"])
                .output()
        {
            let token = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !token.is_empty() && output.status.success() {
                env.push(format!("GH_TOKEN={token}"));
            }
        }

        let config = Config {
            image: Some(image.to_string()),
            env: Some(env),
            host_config: Some(bollard::models::HostConfig {
                binds: Some(binds),
                // No group_add needed — agent runs as root and owns the socket mount.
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
        if let Some(entry) = archive.entries()?.next() {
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

        Ok(info.state.and_then(|s| s.running).unwrap_or(false))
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

    /// Block until the container exits, returning its exit code.
    /// Uses Docker's wait API — no polling, purely event-driven.
    pub async fn wait_for_exit(&self) -> Result<i64> {
        let mut stream = self.docker.wait_container(
            &self.container_id,
            Some(WaitContainerOptions {
                condition: "not-running",
            }),
        );

        if let Some(result) = stream.next().await {
            let body = result.context("wait_container stream error")?;
            return Ok(body.status_code);
        }

        // Stream ended without a result — treat as exit code 0
        Ok(0)
    }
}

/// Rewrite an SSH config for use inside a container.
///
/// Strips macOS-only directives (`UseKeychain`, `AddKeysToAgent`, `Include`,
/// OrbStack comments) and rewrites home-relative paths so they resolve inside
/// the container at `/home/agent`.
pub fn rewrite_ssh_config(host_config: &str, home_dir: &str) -> String {
    let filtered: String = host_config
        .lines()
        .filter(|line| {
            let trimmed = line.trim().to_lowercase();
            // Strip macOS-only directives and host-specific includes
            !(trimmed.starts_with("usekeychain")
                || trimmed.starts_with("addkeystoagent")
                || trimmed.starts_with("include")
                || (trimmed.starts_with('#') && trimmed.contains("orbstack")))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let result = filtered.replace(home_dir, "/home/agent");
    // Rewrite ~/.ssh -> /home/agent/.ssh-host (tilde form used in most configs)
    let result = result.replace("~/.ssh", "/home/agent/.ssh-host");
    // Also fix absolute paths that reference .ssh directly
    result.replace("/home/agent/.ssh/", "/home/agent/.ssh-host/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ssh_rewrite_strips_usekeychain() {
        let input = "Host *\n  UseKeychain yes\n  IdentityFile ~/.ssh/id_ed25519";
        let result = rewrite_ssh_config(input, "/Users/mark");
        assert!(
            !result.contains("UseKeychain"),
            "UseKeychain should be stripped"
        );
    }

    #[test]
    fn test_ssh_rewrite_strips_addkeystoagent() {
        let input = "Host *\n  AddKeysToAgent yes\n  IdentityFile ~/.ssh/id_ed25519";
        let result = rewrite_ssh_config(input, "/Users/mark");
        assert!(
            !result.contains("AddKeysToAgent"),
            "AddKeysToAgent should be stripped"
        );
    }

    #[test]
    fn test_ssh_rewrite_strips_include() {
        let input = "Include ~/.ssh/config.d/*\nHost *\n  IdentityFile ~/.ssh/id_ed25519";
        let result = rewrite_ssh_config(input, "/Users/mark");
        assert!(!result.contains("Include"), "Include should be stripped");
    }

    #[test]
    fn test_ssh_rewrite_preserves_normal_lines() {
        let input = "Host *\n  IdentityFile ~/.ssh/id_ed25519";
        let result = rewrite_ssh_config(input, "/Users/mark");
        assert!(result.contains("Host *"), "Host line should be preserved");
        assert!(
            result.contains("IdentityFile"),
            "IdentityFile line should be preserved"
        );
    }

    #[test]
    fn test_ssh_rewrite_case_insensitive() {
        let input = "Host *\n  USEKEYCHAIN yes\n  IdentityFile ~/.ssh/id_ed25519";
        let result = rewrite_ssh_config(input, "/Users/mark");
        assert!(
            !result.contains("USEKEYCHAIN"),
            "USEKEYCHAIN (uppercase) should be stripped"
        );
    }
}
