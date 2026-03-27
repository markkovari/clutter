import { useState } from "react";
import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { api } from "@/api/client";

export function useProjects() {
  const { data: projects = [] } = useQuery({
    queryKey: ["projects"],
    queryFn: api.projects.list,
  });
  return projects;
}

export function useCreateProject(onSuccess?: () => void) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ name, repoUrl, description }: { name: string; repoUrl: string; description?: string }) =>
      api.projects.create(name, repoUrl, description),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["projects"] });
      onSuccess?.();
    },
  });
}

export function useDeleteProject(onSuccess?: () => void) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => api.projects.delete(id),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["projects"] });
      onSuccess?.();
    },
  });
}

export function useProjectTasks(projectId: string | null) {
  const { data: tasks = [] } = useQuery({
    queryKey: ["project-tasks", projectId],
    queryFn: () => api.projects.tasks(projectId!),
    enabled: !!projectId,
  });
  return tasks;
}

export function useAddProjectTask(projectId: string | null) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (description: string) => api.projects.createTask(projectId!, description),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["project-tasks", projectId] });
      qc.invalidateQueries({ queryKey: ["tasks"] });
    },
  });
}

export function useCollapsibleGroups() {
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());

  const toggle = (group: string) => {
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (next.has(group)) next.delete(group);
      else next.add(group);
      return next;
    });
  };

  return { collapsed, toggle };
}
