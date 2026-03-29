use std::path::Path;

use crate::cmd;
use crate::nats_client::NatsPublisher;
use crate::state::{AgentState, StepStatus};

use super::{Config, log_step};

pub(crate) async fn step_k8s_provision(
    config: &Config,
    state: &mut AgentState,
    state_file: &Path,
    nats: &mut NatsPublisher,
) {
    log_step(state, nats, "k8s.provision", "running", state_file).await;
    nats.publish_event("k8s.provision", "started", None).await;
    state.log(&format!(
        "Provisioning K8s namespace: {}",
        config.k8s_namespace
    ));

    let _ = cmd::run(
        "kubectl",
        &["create", "namespace", &config.k8s_namespace],
        None,
    )
    .await;

    let _ = cmd::run(
        "kubectl",
        &[
            "label",
            "namespace",
            &config.k8s_namespace,
            &format!("clutter/agent-id={}", config.agent_id),
            "clutter/managed=true",
            "--overwrite",
        ],
        None,
    )
    .await;

    state.add_step("k8s.provision", StepStatus::Success, None, None);
    nats.publish_event("k8s.provision", "success", None).await;
    state.log("Namespace ready");
}
