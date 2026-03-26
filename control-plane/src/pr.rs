use anyhow::{bail, Context, Result};
use tracing::info;

/// Create a pull request via the GitHub CLI (`gh`).
/// Returns the URL of the created PR.
///
/// Requires `gh` to be authenticated and available in PATH.
pub async fn create_pr(
    repo_path: &str,
    branch: &str,
    base: &str,
    title: &str,
    body: &str,
) -> Result<String> {
    // Push the branch first
    let push_output = tokio::process::Command::new("git")
        .args(["-C", repo_path, "push", "--set-upstream", "origin", branch])
        .output()
        .await
        .context("Failed to run git push")?;

    if !push_output.status.success() {
        let stderr = String::from_utf8_lossy(&push_output.stderr);
        bail!("git push failed: {stderr}");
    }

    info!(branch = %branch, "Branch pushed, creating PR");

    // Create PR via gh CLI
    let output = tokio::process::Command::new("gh")
        .args([
            "pr", "create",
            "--repo", &format!("origin"),
            "--head", branch,
            "--base", base,
            "--title", title,
            "--body", body,
        ])
        .current_dir(repo_path)
        .output()
        .await
        .context("Failed to run gh pr create")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("gh pr create failed: {stderr}");
    }

    let pr_url = String::from_utf8_lossy(&output.stdout).trim().to_string();
    info!(url = %pr_url, "PR created");
    Ok(pr_url)
}

/// Commit all changes in repo_path to a new branch and push.
/// Returns the branch name.
pub async fn commit_and_push(
    repo_path: &str,
    branch: &str,
    commit_message: &str,
) -> Result<()> {
    for (args, label) in [
        (
            vec!["checkout", "-b", branch],
            "git checkout -b",
        ),
        (vec!["add", "-A"], "git add"),
    ] {
        let out = tokio::process::Command::new("git")
            .args(["-C", repo_path])
            .args(&args)
            .output()
            .await
            .with_context(|| format!("Failed to run {label}"))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            bail!("{label} failed: {stderr}");
        }
    }

    // Commit
    let out = tokio::process::Command::new("git")
        .args(["-C", repo_path, "commit", "-m", commit_message])
        .output()
        .await
        .context("Failed to run git commit")?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        // "nothing to commit" is not an error for our purposes
        if stderr.contains("nothing to commit") || String::from_utf8_lossy(&out.stdout).contains("nothing to commit") {
            info!("Nothing to commit on branch {branch}");
            return Ok(());
        }
        bail!("git commit failed: {stderr}");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    // PR creation requires a live git repo + gh auth; integration tests only.
    // Unit tests would require mocking tokio::process::Command which is out of scope here.
}
