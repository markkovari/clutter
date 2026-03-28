import { useQuery } from "@tanstack/react-query";
import { api } from "@/api/client";
import type { ProjectStats } from "@clutter/types";

interface ProjectStatsBarProps {
  projectId: string;
}

export function ProjectStatsBar({ projectId }: ProjectStatsBarProps) {
  const { data: stats } = useQuery<ProjectStats>({
    queryKey: ["project-stats", projectId],
    queryFn: () => api.projects.stats(projectId),
    refetchInterval: 30_000,
  });

  if (!stats) return null;

  return (
    <div className="flex gap-4 text-sm">
      <span className="text-muted-foreground">{stats.tasks_open} open</span>
      <span className="text-warning">{stats.tasks_active} active</span>
      <span className="text-success">{stats.tasks_done} done</span>
      <span className="text-destructive">{stats.tasks_failed} failed</span>
      {stats.knowledge_count > 0 && (
        <span className="text-primary">{stats.knowledge_count} knowledge</span>
      )}
      <span className="text-muted-foreground ml-auto">{stats.tasks_total} total</span>
    </div>
  );
}
