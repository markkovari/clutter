import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { api } from "@/api/client";
import type { TaskCounts } from "@clutter/types";

export function useTasks() {
  const { data: tasks = [], isLoading } = useQuery({
    queryKey: ["tasks"],
    queryFn: api.tasks.list,
  });

  const counts: TaskCounts = {
    open: tasks.filter((t) => t.status === "open").length,
    active: tasks.filter((t) => ["claimed", "in_progress"].includes(t.status)).length,
    done: tasks.filter((t) => t.status === "done").length,
    failed: tasks.filter((t) => t.status === "failed").length,
  };

  return { tasks, isLoading, counts };
}

export function useAddTask(onSuccess?: () => void) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ description, repoUrl }: { description: string; repoUrl?: string }) =>
      api.tasks.create(description, repoUrl),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["tasks"] });
      onSuccess?.();
    },
  });
}

export function useFailures() {
  const { data: failures = [] } = useQuery({
    queryKey: ["failures"],
    queryFn: api.events.failures,
  });
  return failures;
}
