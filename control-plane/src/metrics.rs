use crate::resources::ResourceMonitor;
use crate::store::EventStore;

/// Render Prometheus text-format metrics from the event store and resource monitor.
pub async fn render_metrics(store: &EventStore, monitor: &ResourceMonitor) -> String {
    let mut out = String::with_capacity(1024);

    // ── Task metrics ─────────────────────────────────────────────────────────

    if let Ok(stats) = store.get_stats().await {
        out.push_str("# HELP clutter_tasks_total Total tasks by status\n");
        out.push_str("# TYPE clutter_tasks_total gauge\n");
        push_metric(
            &mut out,
            "clutter_tasks_total",
            Some("open"),
            stats.tasks_open,
        );
        push_metric(
            &mut out,
            "clutter_tasks_total",
            Some("done"),
            stats.tasks_done,
        );
        push_metric(
            &mut out,
            "clutter_tasks_total",
            Some("failed"),
            stats.tasks_failed,
        );
        push_metric(
            &mut out,
            "clutter_tasks_total",
            Some("in_progress"),
            stats.tasks_in_progress,
        );
        push_metric(
            &mut out,
            "clutter_tasks_total",
            Some("claimed"),
            stats.tasks_claimed,
        );

        out.push_str("\n# HELP clutter_task_duration_seconds Average task duration\n");
        out.push_str("# TYPE clutter_task_duration_seconds gauge\n");
        push_float(
            &mut out,
            "clutter_task_duration_seconds",
            stats.avg_duration_secs,
        );

        out.push_str("\n# HELP clutter_success_rate_24h Task success rate (24h window)\n");
        out.push_str("# TYPE clutter_success_rate_24h gauge\n");
        push_float(&mut out, "clutter_success_rate_24h", stats.success_rate_24h);
    }

    // ── System resource metrics ──────────────────────────────────────────────

    if let Some(snapshot) = monitor.snapshot().await {
        out.push_str("\n# HELP clutter_system_cpu_percent System CPU usage\n");
        out.push_str("# TYPE clutter_system_cpu_percent gauge\n");
        push_float(
            &mut out,
            "clutter_system_cpu_percent",
            snapshot.system.cpu_usage_pct as f64,
        );

        out.push_str("\n# HELP clutter_system_memory_percent System memory usage\n");
        out.push_str("# TYPE clutter_system_memory_percent gauge\n");
        push_float(
            &mut out,
            "clutter_system_memory_percent",
            snapshot.system.memory_usage_pct as f64,
        );

        out.push_str("\n# HELP clutter_agents_active Number of active agents\n");
        out.push_str("# TYPE clutter_agents_active gauge\n");
        push_metric(
            &mut out,
            "clutter_agents_active",
            None::<&str>,
            snapshot.agents.len() as u32,
        );
    }

    out
}

/// Append a gauge line with an optional `status` label.
fn push_metric(out: &mut String, name: &str, status: Option<&str>, value: u32) {
    use std::fmt::Write;
    match status {
        Some(s) => writeln!(out, "{name}{{status=\"{s}\"}} {value}"),
        None => writeln!(out, "{name} {value}"),
    }
    .ok();
}

/// Append a floating-point gauge line (no labels).
fn push_float(out: &mut String, name: &str, value: f64) {
    use std::fmt::Write;
    writeln!(out, "{name} {value:.1}").ok();
}
