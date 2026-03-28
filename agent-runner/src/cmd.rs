use anyhow::{Context, Result};
use std::path::Path;
use tokio::process::Command;

/// Output of a shell command.
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub success: bool,
    #[allow(dead_code)]
    pub code: Option<i32>,
}

/// Run a command, capturing stdout/stderr.
pub async fn run(program: &str, args: &[&str], cwd: Option<&Path>) -> Result<Output> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let output = cmd
        .output()
        .await
        .with_context(|| format!("Failed to run {program}"))?;

    Ok(Output {
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
        success: output.status.success(),
        code: output.status.code(),
    })
}

/// Check if a command is available in PATH.
pub fn which(cmd: &str) -> bool {
    std::process::Command::new("which")
        .arg(cmd)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Check if a K8s cluster is actually reachable (not just kubectl binary exists).
pub async fn cluster_reachable() -> bool {
    run("kubectl", &["cluster-info", "--request-timeout=3s"], None)
        .await
        .map(|o| o.success)
        .unwrap_or(false)
}
