import type { Task, Project, PipelineEvent, KnowledgeChunk, ClusterInfo, ProjectStats, TaskTemplate, Alert, StatsResponse, CostsResponse } from "@clutter/types";

const BASE = "";

async function json<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${BASE}${url}`, init);
  if (!res.ok) throw new Error(await res.text());
  return res.json();
}

export const api = {
  projects: {
    list: () => json<Project[]>("/api/projects"),
    get: (id: string) => json<Project>(`/api/projects/${id}`),
    create: (name: string, repo_url: string, description?: string) =>
      json<{ id: string }>("/api/projects", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ name, repo_url, ...(description ? { description } : {}) }),
      }),
    update: (id: string, body: { name?: string; repo_url?: string; description?: string | null }) =>
      fetch(`${BASE}/api/projects/${id}`, {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
      }),
    delete: (id: string) => fetch(`${BASE}/api/projects/${id}`, { method: "DELETE" }),
    tasks: (id: string) => json<Task[]>(`/api/projects/${id}/tasks`),
    createTask: (projectId: string, description: string) =>
      json<{ id: string }>(`/api/projects/${projectId}/tasks`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ description }),
      }),
    stats: (id: string) => json<ProjectStats>(`/api/projects/${id}/stats`),
    templates: (id: string) => json<TaskTemplate[]>(`/api/projects/${id}/templates`),
    createTemplate: (projectId: string, name: string, description: string) =>
      json<void>(`/api/projects/${projectId}/templates`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ name, description }),
      }),
    deleteTemplate: (id: string) => fetch(`${BASE}/api/templates/${id}`, { method: "DELETE" }),
  },
  tasks: {
    list: () => json<Task[]>("/api/tasks"),
    get: (id: string) => json<Task>(`/api/tasks/${id}`),
    create: (description: string, repo_url?: string) =>
      json<{ id: string }>("/api/tasks", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ description, ...(repo_url ? { repo_url } : {}) }),
      }),
    update: (id: string, body: { description?: string; repo_url?: string | null }) =>
      fetch(`${BASE}/api/tasks/${id}`, {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
      }),
    delete: (id: string) => fetch(`${BASE}/api/tasks/${id}`, { method: "DELETE" }),
    requeue: (id: string) => fetch(`${BASE}/api/tasks/${id}/requeue`, { method: "POST" }),
    events: (id: string) => json<PipelineEvent[]>(`/api/tasks/${id}/events`),
  },
  events: {
    failures: () => json<PipelineEvent[]>("/api/events/failures"),
  },
  knowledge: {
    search: (q: string, limit = 10) =>
      json<KnowledgeChunk[]>(`/api/knowledge/search?q=${encodeURIComponent(q)}&limit=${limit}`),
    semantic: (q: string, limit = 10) =>
      json<KnowledgeChunk[]>(`/api/knowledge/semantic?q=${encodeURIComponent(q)}&limit=${limit}`),
    browse: (params: { agent_id?: string; role?: string; tag?: string; limit?: number; offset?: number }) => {
      const qs = new URLSearchParams();
      if (params.agent_id) qs.set("agent_id", params.agent_id);
      if (params.role) qs.set("role", params.role);
      if (params.tag) qs.set("tag", params.tag);
      if (params.limit) qs.set("limit", String(params.limit));
      if (params.offset) qs.set("offset", String(params.offset));
      return json<{ items: KnowledgeChunk[]; total: number }>(`/api/knowledge/browse?${qs}`);
    },
    delete: (id: string) => fetch(`${BASE}/api/knowledge/${id}`, { method: "DELETE" }),
  },
  agents: {
    kill: (id: string) => fetch(`${BASE}/api/agents/${id}/kill`, { method: "POST" }),
  },
  cluster: {
    info: () => json<ClusterInfo>("/api/cluster"),
  },
  alerts: {
    list: () => json<Alert[]>("/api/alerts"),
  },
  stats: {
    get: () => json<StatsResponse>("/api/stats"),
  },
  costs: {
    get: () => json<CostsResponse>("/api/costs"),
  },
};
