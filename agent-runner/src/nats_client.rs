use async_nats::Client;
use tracing::warn;

pub struct NatsPublisher {
    client: Option<Client>,
    agent_id: String,
    task_id: String,
    log_buffer: Vec<String>,
}

impl NatsPublisher {
    pub async fn connect(nats_url: &str, agent_id: &str, task_id: &str) -> Self {
        let client = async_nats::connect(nats_url).await.ok();
        if client.is_some() {
            tracing::info!(url = %nats_url, "Connected to NATS");
        } else {
            warn!(url = %nats_url, "Failed to connect to NATS — events will not be published");
        }
        Self {
            client,
            agent_id: agent_id.to_string(),
            task_id: task_id.to_string(),
            log_buffer: Vec::new(),
        }
    }

    pub fn disabled(agent_id: &str, task_id: &str) -> Self {
        Self {
            client: None,
            agent_id: agent_id.to_string(),
            task_id: task_id.to_string(),
            log_buffer: Vec::new(),
        }
    }

    pub async fn publish_event(&self, stage: &str, status: &str, error: Option<&str>) {
        let Some(client) = &self.client else { return };
        let now = chrono::Utc::now().to_rfc3339();
        let error_json = match error {
            Some(e) => format!(
                "\"{}\"",
                e.replace('"', "\\\"").chars().take(500).collect::<String>()
            ),
            None => "null".to_string(),
        };
        let payload = format!(
            r#"{{"agent_id":"{}","task_id":"{}","stage":"{}","status":"{}","error":{},"timestamp":"{}"}}"#,
            self.agent_id, self.task_id, stage, status, error_json, now
        );
        let subject = format!("agent.{}.pipeline", self.agent_id);
        if let Err(e) = client.publish(subject, payload.into()).await {
            warn!("Failed to publish NATS event: {e}");
        }
    }

    pub async fn buffer_log(&mut self, line: &str) {
        self.log_buffer.push(line.to_string());
        if self.log_buffer.len() >= 5 {
            self.flush_logs().await;
        }
    }

    pub async fn flush_logs(&mut self) {
        if self.log_buffer.is_empty() {
            return;
        }
        let Some(client) = &self.client else {
            self.log_buffer.clear();
            return;
        };
        let lines_json: Vec<String> = self
            .log_buffer
            .iter()
            .map(|l| format!("\"{}\"", l.replace('\\', "\\\\").replace('"', "\\\"")))
            .collect();
        let payload = format!(
            r#"{{"agent_id":"{}","task_id":"{}","lines":[{}]}}"#,
            self.agent_id,
            self.task_id,
            lines_json.join(",")
        );
        let subject = format!("agent.{}.logs", self.agent_id);
        let _ = client.publish(subject, payload.into()).await;
        self.log_buffer.clear();
    }

    pub async fn publish_conversation(&self, role: &str, content: &str) {
        let Some(client) = &self.client else { return };
        let now = chrono::Utc::now().to_rfc3339();
        let escaped = content
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n");
        let payload = format!(
            r#"{{"agent_id":"{}","task_id":"{}","role":"{}","content":"{}","timestamp":"{}"}}"#,
            self.agent_id, self.task_id, role, escaped, now
        );
        let subject = format!("agent.{}.conversation", self.agent_id);
        let _ = client.publish(subject, payload.into()).await;
    }
}
