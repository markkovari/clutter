use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use tracing::{error, info, warn};

use crate::resources::ResourceMonitor;
use crate::store::EventStore;

// ── Condition & Severity enums ───────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AlertCondition {
    HighCpuPressure,
    HighFailureRate,
    QueueBacklog,
    DependencyDown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Warn,
    Critical,
}

// ── Rule & Alert structs ─────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct AlertRule {
    pub name: String,
    pub condition: AlertCondition,
    pub threshold: f64,
    pub cooldown_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Alert {
    pub rule_name: String,
    pub message: String,
    pub severity: Severity,
    pub fired_at: DateTime<Utc>,
}

// ── AlertEngine ──────────────────────────────────────────────────────────────

const MAX_ALERTS: usize = 100;

struct EngineState {
    fired_alerts: VecDeque<Alert>,
    /// Track last fire time per rule name for cooldown.
    last_fired: std::collections::HashMap<String, DateTime<Utc>>,
    /// Consecutive high-CPU checks (need 2 to fire).
    consecutive_cpu_high: u32,
}

#[derive(Clone)]
pub struct AlertEngine {
    state: Arc<RwLock<EngineState>>,
    store: Arc<EventStore>,
    resource_monitor: ResourceMonitor,
    webhook_url: Option<String>,
    rules: Arc<Vec<AlertRule>>,
}

impl AlertEngine {
    pub fn new(
        store: Arc<EventStore>,
        resource_monitor: ResourceMonitor,
        webhook_url: Option<String>,
    ) -> Self {
        let rules = vec![
            AlertRule {
                name: "high_cpu_pressure".into(),
                condition: AlertCondition::HighCpuPressure,
                threshold: 85.0,
                cooldown_secs: 300,
            },
            AlertRule {
                name: "high_failure_rate".into(),
                condition: AlertCondition::HighFailureRate,
                threshold: 20.0,
                cooldown_secs: 600,
            },
            AlertRule {
                name: "queue_backlog".into(),
                condition: AlertCondition::QueueBacklog,
                threshold: 20.0,
                cooldown_secs: 300,
            },
        ];

        Self {
            state: Arc::new(RwLock::new(EngineState {
                fired_alerts: VecDeque::with_capacity(MAX_ALERTS),
                last_fired: std::collections::HashMap::new(),
                consecutive_cpu_high: 0,
            })),
            store,
            resource_monitor,
            webhook_url,
            rules: Arc::new(rules),
        }
    }

    /// Return a clone of the recent alerts (for the API).
    pub async fn recent_alerts(&self) -> Vec<Alert> {
        let state = self.state.read().await;
        state.fired_alerts.iter().cloned().collect()
    }

    /// Run the evaluation loop as a background task (every 60 seconds).
    pub async fn run(self) {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            self.evaluate().await;
        }
    }

    async fn evaluate(&self) {
        let now = Utc::now();

        for rule in self.rules.iter() {
            // Check cooldown
            {
                let state = self.state.read().await;
                if let Some(last) = state.last_fired.get(&rule.name) {
                    let elapsed = (now - *last).num_seconds();
                    if elapsed < rule.cooldown_secs as i64 {
                        continue;
                    }
                }
            }

            let result = self.check_rule(rule).await;
            if let Some((message, severity)) = result {
                let alert = Alert {
                    rule_name: rule.name.clone(),
                    message,
                    severity,
                    fired_at: now,
                };

                warn!(rule = %alert.rule_name, msg = %alert.message, "Alert fired");

                // Store alert and update cooldown
                {
                    let mut state = self.state.write().await;
                    if state.fired_alerts.len() >= MAX_ALERTS {
                        state.fired_alerts.pop_front();
                    }
                    state.fired_alerts.push_back(alert.clone());
                    state.last_fired.insert(rule.name.clone(), now);
                }

                // Send webhook if configured
                if let Some(ref url) = self.webhook_url {
                    Self::send_webhook(url, &alert).await;
                }
            }
        }
    }

    /// Check a single rule against current state. Returns Some((message, severity))
    /// if the rule should fire.
    async fn check_rule(&self, rule: &AlertRule) -> Option<(String, Severity)> {
        match rule.condition {
            AlertCondition::HighCpuPressure => {
                let snapshot = self.resource_monitor.snapshot().await?;
                let cpu = snapshot.system.cpu_usage_pct as f64;

                let mut state = self.state.write().await;
                if cpu > rule.threshold {
                    state.consecutive_cpu_high += 1;
                } else {
                    state.consecutive_cpu_high = 0;
                    return None;
                }

                if state.consecutive_cpu_high >= 2 {
                    Some((
                        format!(
                            "CPU at {cpu:.1}% (>{} for 2 consecutive checks)",
                            rule.threshold
                        ),
                        Severity::Critical,
                    ))
                } else {
                    None
                }
            }
            AlertCondition::HighFailureRate => {
                let stats = self.store.get_stats().await.ok()?;
                let total_completed = stats.tasks_done.saturating_add(stats.tasks_failed);
                if total_completed == 0 {
                    return None;
                }
                let failure_pct = (stats.failures_24h as f64 / total_completed as f64) * 100.0;
                if failure_pct > rule.threshold {
                    Some((
                        format!(
                            "Failure rate {failure_pct:.1}% in last 24h (>{} threshold)",
                            rule.threshold
                        ),
                        Severity::Warn,
                    ))
                } else {
                    None
                }
            }
            AlertCondition::QueueBacklog => {
                let open = self.store.count_open_tasks().await.ok()?;
                if (open as f64) > rule.threshold {
                    Some((
                        format!(
                            "Queue depth {open} open tasks (>{} threshold)",
                            rule.threshold
                        ),
                        Severity::Warn,
                    ))
                } else {
                    None
                }
            }
            AlertCondition::DependencyDown => {
                // Not wired to any check yet — reserved for future use.
                None
            }
        }
    }

    async fn send_webhook(url: &str, alert: &Alert) {
        let client = reqwest::Client::new();
        match client.post(url).json(alert).send().await {
            Ok(resp) => {
                info!(status = %resp.status(), "Webhook delivered for alert {}", alert.rule_name);
            }
            Err(e) => {
                error!(err = %e, "Failed to deliver webhook for alert {}", alert.rule_name);
            }
        }
    }
}
