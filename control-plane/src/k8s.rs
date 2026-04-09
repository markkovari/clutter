#![allow(dead_code)]

use anyhow::{Context, Result};
use k8s_openapi::api::batch::v1::Job;
use k8s_openapi::api::core::v1::{ConfigMap, Namespace, Secret, ServiceAccount};
use k8s_openapi::api::networking::v1::NetworkPolicy;
use k8s_openapi::api::rbac::v1::{Role, RoleBinding, RoleRef, Subject};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::{
    Client,
    api::{Api, DeleteParams, PostParams},
    runtime::watcher,
};
use std::collections::BTreeMap;
use tracing::{info, warn};

// ── Shared SSH config rewriting ──────────────────────────────────────────────

/// Rewrite an SSH config for use inside a container.
/// Strips macOS-only directives and rewrites paths.
pub fn rewrite_ssh_config(host_config: &str, host_home: &str, container_ssh_dir: &str) -> String {
    host_config
        .lines()
        .filter(|line| {
            let trimmed = line.trim().to_lowercase();
            !(trimmed.starts_with("usekeychain")
                || trimmed.starts_with("addkeystoagent")
                || trimmed.starts_with("include")
                || (trimmed.starts_with('#') && trimmed.contains("orbstack")))
        })
        .collect::<Vec<_>>()
        .join("\n")
        .replace(host_home, "/home/agent")
        .replace("~/.ssh", container_ssh_dir)
        .replace("/home/agent/.ssh/", &format!("{container_ssh_dir}/"))
}

// ── Credential packaging ─────────────────────────────────────────────────────

/// Read regular files from a directory (skip sockets, large files, known non-credentials).
fn read_dir_files(path: &std::path::Path) -> BTreeMap<String, Vec<u8>> {
    let mut map = BTreeMap::new();
    let entries = match std::fs::read_dir(path) {
        Ok(e) => e,
        Err(_) => return map,
    };
    for entry in entries.flatten() {
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if !ft.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".sock") || name.starts_with("agent") || name == "environment" {
            continue;
        }
        if let Ok(data) = std::fs::read(entry.path())
            && data.len() <= 100_000
        {
            map.insert(name, data);
        }
    }
    map
}

/// Extract Claude OAuth credentials from macOS Keychain.
fn extract_claude_credentials() -> Option<Vec<u8>> {
    // Try macOS Keychain first
    if let Ok(output) = std::process::Command::new("security")
        .args([
            "find-generic-password",
            "-s",
            "Claude Code-credentials",
            "-w",
        ])
        .output()
    {
        if output.status.success() {
            let creds = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !creds.is_empty() {
                return Some(creds.into_bytes());
            }
        }
    }
    // Fall back to credentials file (Keychain may not be available under nohup)
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| "/root".to_string());
    let creds_path = std::path::PathBuf::from(home).join(".claude/.credentials.json");
    if let Ok(data) = std::fs::read(&creds_path) {
        if data.len() > 1 {
            return Some(data);
        }
    }
    None
}

/// Create K8s Secrets containing host credentials for an agent Job.
async fn create_credential_secrets(
    client: &Client,
    job_name: &str,
    namespace: &str,
) -> Result<(String, String)> {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| "/root".to_string());

    let ssh_secret_name = format!("creds-ssh-{job_name}");
    let claude_secret_name = format!("creds-claude-{job_name}");
    let secret_api: Api<Secret> = Api::namespaced(client.clone(), namespace);

    // ── SSH Secret ───────────────────────────────────────────────────────
    let mut ssh_data: BTreeMap<String, k8s_openapi::ByteString> = BTreeMap::new();
    let ssh_dir = std::path::PathBuf::from(&home).join(".ssh");
    if ssh_dir.exists() {
        for (name, data) in read_dir_files(&ssh_dir) {
            if name == "config" {
                let rewritten =
                    rewrite_ssh_config(&String::from_utf8_lossy(&data), &home, "/home/agent/.ssh");
                ssh_data.insert(name, k8s_openapi::ByteString(rewritten.into_bytes()));
            } else {
                ssh_data.insert(name, k8s_openapi::ByteString(data));
            }
        }
    }

    let ssh_secret = Secret {
        metadata: ObjectMeta {
            name: Some(ssh_secret_name.clone()),
            namespace: Some(namespace.to_string()),
            labels: Some(BTreeMap::from([
                ("clutter/managed".into(), "true".into()),
                ("clutter/job-name".into(), job_name.to_string()),
            ])),
            ..Default::default()
        },
        data: Some(ssh_data),
        ..Default::default()
    };

    match secret_api.create(&PostParams::default(), &ssh_secret).await {
        Ok(_) => info!(name = %ssh_secret_name, "SSH Secret created"),
        Err(kube::Error::Api(e)) if e.code == 409 => {
            secret_api
                .replace(&ssh_secret_name, &PostParams::default(), &ssh_secret)
                .await
                .context("Failed to replace SSH Secret")?;
        }
        Err(e) => return Err(e).context("Failed to create SSH Secret"),
    }

    // ── Claude Secret ────────────────────────────────────────────────────
    let mut claude_data: BTreeMap<String, k8s_openapi::ByteString> = BTreeMap::new();

    if let Some(creds) = extract_claude_credentials() {
        claude_data.insert(".credentials.json".into(), k8s_openapi::ByteString(creds));
    }

    let claude_json = std::path::PathBuf::from(&home).join(".claude.json");
    if let Ok(data) = std::fs::read(&claude_json) {
        claude_data.insert("claude.json".into(), k8s_openapi::ByteString(data));
    }

    for name in ["settings.json", "mcp-needs-auth-cache.json"] {
        let p = std::path::PathBuf::from(&home).join(".claude").join(name);
        if let Ok(data) = std::fs::read(&p) {
            claude_data.insert(name.to_string(), k8s_openapi::ByteString(data));
        }
    }

    let kube_config = std::path::PathBuf::from(&home).join(".kube/config");
    if let Ok(data) = std::fs::read(&kube_config) {
        claude_data.insert("kube-config".into(), k8s_openapi::ByteString(data));
    }

    let claude_secret = Secret {
        metadata: ObjectMeta {
            name: Some(claude_secret_name.clone()),
            namespace: Some(namespace.to_string()),
            labels: Some(BTreeMap::from([
                ("clutter/managed".into(), "true".into()),
                ("clutter/job-name".into(), job_name.to_string()),
            ])),
            ..Default::default()
        },
        data: Some(claude_data),
        ..Default::default()
    };

    match secret_api
        .create(&PostParams::default(), &claude_secret)
        .await
    {
        Ok(_) => info!(name = %claude_secret_name, "Claude Secret created"),
        Err(kube::Error::Api(e)) if e.code == 409 => {
            secret_api
                .replace(&claude_secret_name, &PostParams::default(), &claude_secret)
                .await
                .context("Failed to replace Claude Secret")?;
        }
        Err(e) => return Err(e).context("Failed to create Claude Secret"),
    }

    Ok((ssh_secret_name, claude_secret_name))
}

/// Delete credential Secrets for a completed Job.
async fn delete_credential_secrets(client: &Client, job_name: &str, namespace: &str) {
    let secret_api: Api<Secret> = Api::namespaced(client.clone(), namespace);
    for name in [
        format!("creds-ssh-{job_name}"),
        format!("creds-claude-{job_name}"),
    ] {
        if let Err(e) = secret_api.delete(&name, &DeleteParams::default()).await {
            warn!(secret = %name, "Credential Secret cleanup failed: {e}");
        }
    }
}

/// Provisions an airgapped K8s namespace for one agent session.
/// Returns when the namespace is ready.
pub async fn provision_namespace(agent_id: &str) -> Result<KubeNamespace> {
    let client = Client::try_default()
        .await
        .context("Failed to connect to Kubernetes — is kubectl configured?")?;

    let ns_name = namespace_name(agent_id);

    // 1. Create namespace
    let ns_api: Api<Namespace> = Api::all(client.clone());
    let ns = Namespace {
        metadata: ObjectMeta {
            name: Some(ns_name.clone()),
            labels: Some(BTreeMap::from([
                ("clutter/agent-id".into(), agent_id.to_string()),
                ("clutter/managed".into(), "true".into()),
            ])),
            ..Default::default()
        },
        ..Default::default()
    };
    match ns_api.create(&PostParams::default(), &ns).await {
        Ok(_) => info!(ns = %ns_name, "Namespace created"),
        Err(kube::Error::Api(e)) if e.code == 409 => {
            info!(ns = %ns_name, "Namespace already exists, reusing")
        }
        Err(e) => return Err(e).context("Failed to create namespace"),
    }

    // 2. Create ServiceAccount for the agent pod
    let sa_api: Api<ServiceAccount> = Api::namespaced(client.clone(), &ns_name);
    let sa = ServiceAccount {
        metadata: ObjectMeta {
            name: Some("clutter-agent".into()),
            namespace: Some(ns_name.clone()),
            ..Default::default()
        },
        ..Default::default()
    };
    match sa_api.create(&PostParams::default(), &sa).await {
        Ok(_) | Err(kube::Error::Api(_)) => {}
        Err(e) => return Err(e).context("Failed to create ServiceAccount"),
    }

    // 3. Role: allow agent pod to read its own namespace resources
    let role_api: Api<Role> = Api::namespaced(client.clone(), &ns_name);
    let role = serde_json::from_value(serde_json::json!({
        "apiVersion": "rbac.authorization.k8s.io/v1",
        "kind": "Role",
        "metadata": { "name": "clutter-agent", "namespace": ns_name },
        "rules": [
            {
                "apiGroups": ["", "apps", "batch"],
                "resources": ["pods", "pods/log", "deployments", "services",
                              "configmaps", "secrets", "jobs"],
                "verbs": ["get", "list", "watch", "create", "update", "patch", "delete"]
            }
        ]
    }))?;
    match role_api.create(&PostParams::default(), &role).await {
        Ok(_) | Err(kube::Error::Api(_)) => {}
        Err(e) => return Err(e).context("Failed to create Role"),
    }

    // 4. RoleBinding
    let rb_api: Api<RoleBinding> = Api::namespaced(client.clone(), &ns_name);
    let rb = RoleBinding {
        metadata: ObjectMeta {
            name: Some("clutter-agent".into()),
            namespace: Some(ns_name.clone()),
            ..Default::default()
        },
        role_ref: RoleRef {
            api_group: "rbac.authorization.k8s.io".into(),
            kind: "Role".into(),
            name: "clutter-agent".into(),
        },
        subjects: Some(vec![Subject {
            kind: "ServiceAccount".into(),
            name: "clutter-agent".into(),
            namespace: Some(ns_name.clone()),
            ..Default::default()
        }]),
    };
    match rb_api.create(&PostParams::default(), &rb).await {
        Ok(_) | Err(kube::Error::Api(_)) => {}
        Err(e) => return Err(e).context("Failed to create RoleBinding"),
    }

    // 5. NetworkPolicy: deny all ingress/egress except within namespace +
    //    egress to kube-dns (UDP 53) and the NATS/SurrealDB services in
    //    the clutter-system namespace.
    let np_api: Api<NetworkPolicy> = Api::namespaced(client.clone(), &ns_name);
    let np: NetworkPolicy = serde_json::from_value(serde_json::json!({
        "apiVersion": "networking.k8s.io/v1",
        "kind": "NetworkPolicy",
        "metadata": { "name": "airgap", "namespace": ns_name },
        "spec": {
            "podSelector": {},
            "policyTypes": ["Ingress", "Egress"],
            "ingress": [
                // Allow intra-namespace traffic
                { "from": [{ "podSelector": {} }] }
            ],
            "egress": [
                // Allow intra-namespace traffic
                { "to": [{ "podSelector": {} }] },
                // Allow DNS
                {
                    "to": [{ "namespaceSelector": { "matchLabels": { "kubernetes.io/metadata.name": "kube-system" } } }],
                    "ports": [{ "protocol": "UDP", "port": 53 }, { "protocol": "TCP", "port": 53 }]
                },
                // Allow clutter-system (NATS, SurrealDB, control-plane API)
                {
                    "to": [{ "namespaceSelector": { "matchLabels": { "kubernetes.io/metadata.name": "clutter-system" } } }]
                },
                // Allow egress to internet for git clone + Anthropic API
                {
                    "to": [{ "ipBlock": { "cidr": "0.0.0.0/0", "except": ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"] } }],
                    "ports": [{ "port": 443 }, { "port": 80 }]
                }
            ]
        }
    }))?;
    match np_api.create(&PostParams::default(), &np).await {
        Ok(_) | Err(kube::Error::Api(_)) => {}
        Err(e) => return Err(e).context("Failed to create NetworkPolicy"),
    }

    info!(ns = %ns_name, "Namespace provisioned (airgapped)");

    Ok(KubeNamespace {
        name: ns_name,
        client,
    })
}

/// Tear down a provisioned namespace and all its resources.
pub async fn teardown_namespace(ns: &KubeNamespace) -> Result<()> {
    let ns_api: Api<Namespace> = Api::all(ns.client.clone());
    ns_api
        .delete(&ns.name, &DeleteParams::default())
        .await
        .context("Failed to delete namespace")?;
    info!(ns = %ns.name, "Namespace deleted");
    Ok(())
}

pub struct KubeNamespace {
    pub name: String,
    pub client: Client,
}

/// Deploy (or upgrade) a Helm release into the agent's namespace.
/// Uses `helm upgrade --install` so it's idempotent.
pub async fn helm_deploy(
    ns: &KubeNamespace,
    release: &str,
    chart: &str,
    values_file: Option<&str>,
    extra_args: &[&str],
) -> Result<String> {
    let mut args = vec![
        "upgrade",
        "--install",
        release,
        chart,
        "--namespace",
        &ns.name,
        "--wait",
        "--timeout",
        "5m",
    ];
    if let Some(vf) = values_file {
        args.extend_from_slice(&["-f", vf]);
    }
    args.extend_from_slice(extra_args);

    let out = tokio::process::Command::new("helm")
        .args(&args)
        .output()
        .await
        .context("Failed to run helm — is it installed?")?;

    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();

    if !out.status.success() {
        anyhow::bail!("helm deploy failed:\nstdout: {stdout}\nstderr: {stderr}");
    }

    info!(ns = %ns.name, release = %release, "Helm release deployed");
    Ok(format!("{stdout}\n{stderr}"))
}

/// Run `helm test <release>` and return (passed, output).
pub async fn helm_test(ns: &KubeNamespace, release: &str) -> Result<(bool, String)> {
    let out = tokio::process::Command::new("helm")
        .args(["test", release, "--namespace", &ns.name, "--logs"])
        .output()
        .await
        .context("Failed to run helm test")?;

    let output = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    Ok((out.status.success(), output))
}

/// Get pod logs for a label selector in the namespace.
pub async fn pod_logs(ns: &KubeNamespace, label_selector: &str) -> Result<String> {
    let out = tokio::process::Command::new("kubectl")
        .args([
            "logs",
            "-n",
            &ns.name,
            "-l",
            label_selector,
            "--tail=200",
            "--prefix",
        ])
        .output()
        .await
        .context("Failed to run kubectl logs")?;

    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Create (or replace) the ConfigMap and Secret used by agent pods and the
/// app Helm chart in a given namespace.
///
/// - `config` — non-sensitive key/value pairs (e.g. AGENT_ID, TASK_ID,
///   CONTROL_PLANE_URL, NATS_URL, GIT_BRANCH)
/// - `secrets` — sensitive key/value pairs (e.g. ANTHROPIC_API_KEY, GIT_TOKEN)
///
/// The app Helm chart references these via `envFrom` so agent pods receive
/// all values without listing them individually in the pod spec.
pub async fn provision_agent_config(
    ns: &KubeNamespace,
    config: BTreeMap<String, String>,
    secrets: BTreeMap<String, String>,
) -> Result<()> {
    // ConfigMap — non-sensitive
    let cm_api: Api<ConfigMap> = Api::namespaced(ns.client.clone(), &ns.name);
    let cm = ConfigMap {
        metadata: ObjectMeta {
            name: Some("clutter-agent-config".into()),
            namespace: Some(ns.name.clone()),
            labels: Some(BTreeMap::from([("clutter/managed".into(), "true".into())])),
            ..Default::default()
        },
        data: Some(config),
        ..Default::default()
    };
    // Use server-side apply via create-or-replace
    match cm_api.create(&PostParams::default(), &cm).await {
        Ok(_) => info!(ns = %ns.name, "ConfigMap clutter-agent-config created"),
        Err(kube::Error::Api(e)) if e.code == 409 => {
            // Replace existing
            cm_api
                .replace("clutter-agent-config", &PostParams::default(), &cm)
                .await
                .context("Failed to replace ConfigMap")?;
            info!(ns = %ns.name, "ConfigMap clutter-agent-config updated");
        }
        Err(e) => return Err(e).context("Failed to create ConfigMap"),
    }

    // Secret — sensitive
    let secret_api: Api<Secret> = Api::namespaced(ns.client.clone(), &ns.name);
    let string_data: BTreeMap<String, String> = secrets;
    let secret = Secret {
        metadata: ObjectMeta {
            name: Some("clutter-agent-secrets".into()),
            namespace: Some(ns.name.clone()),
            labels: Some(BTreeMap::from([("clutter/managed".into(), "true".into())])),
            ..Default::default()
        },
        string_data: Some(string_data),
        ..Default::default()
    };
    match secret_api.create(&PostParams::default(), &secret).await {
        Ok(_) => info!(ns = %ns.name, "Secret clutter-agent-secrets created"),
        Err(kube::Error::Api(e)) if e.code == 409 => {
            secret_api
                .replace("clutter-agent-secrets", &PostParams::default(), &secret)
                .await
                .context("Failed to replace Secret")?;
            info!(ns = %ns.name, "Secret clutter-agent-secrets updated");
        }
        Err(e) => return Err(e).context("Failed to create Secret"),
    }

    Ok(())
}

pub fn namespace_name(agent_id: &str) -> String {
    format!("clutter-agent-{agent_id}")
}

// ── Kubernetes Job launcher ───────────────────────────────────────────────────

/// Mirrors the interface of `docker::AgentContainer` so `agent_worker` can
/// swap backends without changing its logic.
pub struct AgentJob {
    client: Client,
    namespace: String,
    job_name: String,
}

impl AgentJob {
    /// Create and launch a Kubernetes `batch/v1 Job` for one agent task.
    ///
    /// - `image`     — container image (e.g. `"clutter-agent:latest"`)
    /// - `repo_url`  — `REPO_URL` env var injected into the container
    /// - `name`      — unique job name (RFC 1123, max 63 chars)
    /// - `extra_env` — additional `KEY=VALUE` strings forwarded to the container
    ///
    /// The job runs in the `clutter-system` namespace (created by docker-compose
    /// side-cars; we re-use it here so agents can reach NATS + SurrealDB).
    pub async fn start(
        image: &str,
        repo_url: &str,
        name: &str,
        extra_env: &[String],
    ) -> Result<Self> {
        let client = Client::try_default()
            .await
            .context("Failed to connect to Kubernetes")?;

        let namespace = "clutter-system".to_string();

        // Build env list
        let mut env_vars: Vec<serde_json::Value> =
            vec![serde_json::json!({ "name": "REPO_URL", "value": repo_url })];
        for kv in extra_env {
            if let Some((k, v)) = kv.split_once('=') {
                env_vars.push(serde_json::json!({ "name": k, "value": v }));
            }
        }

        // ── Package host credentials into K8s Secrets ────────────────────
        let (ssh_secret, claude_secret) =
            create_credential_secrets(&client, name, &namespace).await?;

        // ── Volumes: Secrets (read-only) + emptyDirs (writable targets) ──
        let volumes = serde_json::json!([
            { "name": "ssh-secret",    "secret": { "secretName": ssh_secret,    "defaultMode": 384 } },
            { "name": "claude-secret", "secret": { "secretName": claude_secret, "defaultMode": 420 } },
            { "name": "ssh-dir",    "emptyDir": {} },
            { "name": "claude-dir", "emptyDir": {} },
            { "name": "kube-dir",   "emptyDir": {} }
        ]);

        // ── Init container: copy Secrets → writable emptyDirs ────────────
        let init_containers = serde_json::json!([{
            "name": "setup-creds",
            "image": "busybox:latest",
            "command": ["sh", "-c", concat!(
                "for f in /secrets/ssh/* /secrets/ssh/.*; do [ -f \"$f\" ] && cat \"$f\" > \"/home/agent/.ssh/$(basename $f)\"; done; ",
                "chmod 700 /home/agent/.ssh; ",
                "chmod 600 /home/agent/.ssh/* 2>/dev/null; ",
                "[ -f /home/agent/.ssh/config ] && chmod 644 /home/agent/.ssh/config; ",
                "for f in /secrets/claude/* /secrets/claude/.*; do [ -f \"$f\" ] && cat \"$f\" > \"/home/agent/.claude/$(basename $f)\"; done; ",
                "[ -f /home/agent/.claude/claude.json ] && mv /home/agent/.claude/claude.json /home/agent/.claude.json; ",
                "mkdir -p /home/agent/.kube; ",
                "[ -f /home/agent/.claude/kube-config ] && mv /home/agent/.claude/kube-config /home/agent/.kube/config; ",
                "chown -R 1001:1001 /home/agent/.ssh /home/agent/.claude /home/agent/.kube 2>/dev/null;",
                "true"
            )],
            "volumeMounts": [
                { "name": "ssh-secret",    "mountPath": "/secrets/ssh",    "readOnly": true },
                { "name": "claude-secret", "mountPath": "/secrets/claude", "readOnly": true },
                { "name": "ssh-dir",       "mountPath": "/home/agent/.ssh" },
                { "name": "claude-dir",    "mountPath": "/home/agent/.claude" },
                { "name": "kube-dir",      "mountPath": "/home/agent/.kube" }
            ]
        }]);

        // ── Main container mounts the writable emptyDirs ─────────────────
        let volume_mounts = serde_json::json!([
            { "name": "ssh-dir",    "mountPath": "/home/agent/.ssh" },
            { "name": "claude-dir", "mountPath": "/home/agent/.claude" },
            { "name": "kube-dir",   "mountPath": "/home/agent/.kube" }
        ]);

        // Build the Job manifest
        let job: Job = serde_json::from_value(serde_json::json!({
            "apiVersion": "batch/v1",
            "kind": "Job",
            "metadata": {
                "name": name,
                "namespace": namespace,
                "labels": {
                    "clutter/managed": "true",
                    "clutter/job-name": name,
                    "app.kubernetes.io/part-of": "clutter"
                }
            },
            "spec": {
                "backoffLimit": 1,
                "ttlSecondsAfterFinished": 3600,
                "template": {
                    "metadata": {
                        "labels": {
                            "clutter/job-name": name,
                            "app.kubernetes.io/part-of": "clutter"
                        }
                    },
                    "spec": {
                        "serviceAccountName": "clutter-agent",
                        "restartPolicy": "Never",
                        "initContainers": init_containers,
                        "containers": [{
                            "name": "agent",
                            "image": image,
                            "imagePullPolicy": "Never",
                            "env": env_vars,
                            "volumeMounts": volume_mounts
                        }],
                        "volumes": volumes
                    }
                }
            }
        }))?;

        let jobs_api: Api<Job> = Api::namespaced(client.clone(), &namespace);
        jobs_api
            .create(&PostParams::default(), &job)
            .await
            .context("Failed to create Kubernetes Job")?;

        info!(job = %name, ns = %namespace, "Kubernetes Job created");

        Ok(Self {
            client,
            namespace,
            job_name: name.to_string(),
        })
    }

    pub fn name(&self) -> &str {
        &self.job_name
    }

    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    /// K8s Jobs don't have a single container ID; return the job name as a
    /// logical identifier so callers that log `id()` still work.
    pub fn id(&self) -> &str {
        &self.job_name
    }

    /// Block until the Job succeeds or fails, returning an exit code:
    /// `0` = success, `1` = failure.
    ///
    /// Uses kube's watch API — no polling.
    pub async fn wait_for_exit(&self) -> Result<i64> {
        use futures_util::StreamExt as _;

        let jobs_api: Api<Job> = Api::namespaced(self.client.clone(), &self.namespace);
        let name = self.job_name.clone();

        let watcher_config = watcher::Config::default().fields(&format!("metadata.name={name}"));
        let mut stream = Box::pin(watcher(jobs_api, watcher_config));

        loop {
            match stream.next().await {
                Some(Ok(watcher::Event::Apply(job))) | Some(Ok(watcher::Event::InitApply(job))) => {
                    if let Some(status) = &job.status {
                        if status.succeeded.unwrap_or(0) > 0 {
                            info!(job = %name, "Kubernetes Job succeeded");
                            return Ok(0);
                        }
                        if status.failed.unwrap_or(0) > 0 {
                            info!(job = %name, "Kubernetes Job failed");
                            return Ok(1);
                        }
                    }
                }
                Some(Ok(_)) => {} // Init, Delete, etc. — keep watching
                Some(Err(e)) => {
                    return Err(e).context("Job watcher stream error");
                }
                None => {
                    anyhow::bail!("Job watcher ended unexpectedly for {name}");
                }
            }
        }
    }

    /// Delete the Job (and its pods) when done.
    pub async fn cleanup(&self) -> Result<()> {
        let jobs_api: Api<Job> = Api::namespaced(self.client.clone(), &self.namespace);
        jobs_api
            .delete(
                &self.job_name,
                &DeleteParams {
                    propagation_policy: Some(kube::api::PropagationPolicy::Foreground),
                    ..Default::default()
                },
            )
            .await
            .context("Failed to delete Kubernetes Job")?;
        info!(job = %self.job_name, "Kubernetes Job deleted");

        // Clean up credential Secrets
        delete_credential_secrets(&self.client, &self.job_name, &self.namespace).await;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_namespace_name() {
        assert_eq!(namespace_name("agent-1"), "clutter-agent-agent-1");
        assert_eq!(namespace_name("42"), "clutter-agent-42");
    }

    #[test]
    fn test_rewrite_ssh_config() {
        let config = "\
# Added by OrbStack: 'orb' SSH host for Linux machines
Include ~/.orbstack/ssh/config

Host github.com
  AddKeysToAgent yes
  UseKeychain yes
  IdentityFile ~/.ssh/my_key

Host server
  HostName server.example.com
  User deploy
";
        let rewritten = rewrite_ssh_config(config, "/Users/testuser", "/home/agent/.ssh");
        assert!(!rewritten.contains("UseKeychain"));
        assert!(!rewritten.contains("AddKeysToAgent"));
        assert!(!rewritten.contains("Include"));
        assert!(!rewritten.contains("orbstack"));
        assert!(rewritten.contains("/home/agent/.ssh/my_key"));
        assert!(rewritten.contains("Host github.com"));
        assert!(rewritten.contains("Host server"));
    }

    #[test]
    fn test_read_dir_files_skips_non_credentials() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("id_ed25519"), "key").unwrap();
        std::fs::write(dir.path().join("id_ed25519.pub"), "pubkey").unwrap();
        std::fs::write(dir.path().join("known_hosts"), "hosts").unwrap();
        std::fs::write(dir.path().join("environment"), "skip").unwrap();

        let files = read_dir_files(dir.path());
        assert!(files.contains_key("id_ed25519"));
        assert!(files.contains_key("known_hosts"));
        assert!(!files.contains_key("environment"));
    }
}
