export interface Project {
  id: string | null;
  name: string;
  repo_url: string;
  description: string | null;
  created_at: string;
  updated_at: string;
}

export interface Task {
  id: string | null;
  description: string;
  repo_url: string | null;
  project_id: string | null;
  status: "open" | "claimed" | "in_progress" | "done" | "failed";
  claimed_by: string | null;
  result: string | null;
  branch_name: string | null;
  pr_url: string | null;
  attempts: number;
  max_attempts: number;
  max_turns: number;
  duration_secs: number;
  created_at: string;
  updated_at: string;
}

export interface PipelineEvent {
  agent_id: string;
  task_id: string;
  stage: string;
  status: "started" | "success" | "failed" | "waiting";
  error: string | null;
  timestamp: string;
}

export interface ConversationTurn {
  agent_id: string;
  task_id: string;
  role: string;
  content: string;
  timestamp: string;
}

export interface AgentStatusEvent {
  agent_id: string;
  status: string;
  iteration: number;
  current_step: string | null;
}

export interface SystemLogEvent {
  agent_id: string;
  task_id: string;
  lines: string[];
}

export type KnowledgeKind = "build_recipe" | "error_fix" | "convention" | "task_summary";

export interface KnowledgeChunk {
  id?: { tb: string; id: { String: string } } | string;
  kind: KnowledgeKind | null;
  content: string;
  source: string;
  agent_id: string | null;
  role: string | null;
  project_id: string | null;
  task_id: string | null;
  tags: string[];
  created_at: string;
}

export interface ProjectStats {
  tasks_total: number;
  tasks_open: number;
  tasks_active: number;
  tasks_done: number;
  tasks_failed: number;
  knowledge_count: number;
  total_duration_secs: number;
  avg_duration_secs: number;
}

export interface TaskTemplate {
  id?: { tb: string; id: { String: string } } | string;
  project_id: string;
  name: string;
  description: string;
  created_at: string;
}

export interface AgentResourceSnapshot {
  agent_id: string;
  cpu_pct: number;
  memory_mb: number;
}

export interface ResourceMetricsEvent {
  system_cpu_pct: number;
  system_memory_pct: number;
  system_memory_used_mb: number;
  system_memory_total_mb: number;
  agents: AgentResourceSnapshot[];
  timestamp: string;
}

export type WsEvent =
  | ({ type: "conversation_turn" } & ConversationTurn)
  | ({ type: "pipeline_event" } & PipelineEvent)
  | ({ type: "task_update" } & { task_id: string; status: string; pr_url: string | null; branch_name: string | null })
  | ({ type: "agent_status" } & AgentStatusEvent)
  | ({ type: "system_log" } & SystemLogEvent)
  | ({ type: "resource_metrics" } & ResourceMetricsEvent);

export interface ClusterInfo {
  backend: string;
  nodes: ClusterNode[];
  totals: ClusterTotals;
  agents: ClusterAgent[];
  schedulable_slots: number;
}

export interface ClusterNode {
  name: string;
  status: string;
  cpu_capacity: number;
  cpu_allocatable: number;
  memory_capacity_mb: number;
  memory_allocatable_mb: number;
  roles: string[];
  version: string;
}

export interface ClusterTotals {
  node_count: number;
  nodes_ready: number;
  cpu_capacity: number;
  cpu_allocatable: number;
  memory_capacity_mb: number;
  memory_allocatable_mb: number;
}

export interface ClusterAgent {
  name: string;
  namespace: string;
  status: string;
  agent_id: string;
  task_id: string;
  started_at: string | null;
}

export interface Alert {
  id: string;
  severity: "warn" | "critical";
  rule_name: string;
  message: string;
  fired_at: string;
}

export interface StatsResponse {
  success_rate_24h: number;
  avg_duration_secs: number;
  failure_stages: { stage: string; count: number }[];
}

export interface CostBreakdown {
  project_id: string;
  project_name: string;
  estimated_cost: number;
}

export interface CostsResponse {
  total_estimated_cost: number;
  projects: CostBreakdown[];
}

export type TaskStatus = Task["status"];

export interface TaskCounts {
  open: number;
  active: number;
  done: number;
  failed: number;
}

export interface StatusGroup {
  key: string;
  label: string;
  statuses: TaskStatus[];
}

export const STATUS_GROUPS: StatusGroup[] = [
  { key: "open", label: "Open", statuses: ["open"] },
  { key: "active", label: "Active", statuses: ["claimed", "in_progress"] },
  { key: "done", label: "Done", statuses: ["done"] },
  { key: "failed", label: "Failed", statuses: ["failed"] },
];
