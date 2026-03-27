import type { Task, PipelineEvent, KnowledgeChunk } from "./types";

const BASE = "";

async function json<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${BASE}${url}`, init);
  if (!res.ok) throw new Error(await res.text());
  return res.json();
}

export const api = {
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
  },
  agents: {
    kill: (id: string) => fetch(`${BASE}/api/agents/${id}/kill`, { method: "POST" }),
  },
};
