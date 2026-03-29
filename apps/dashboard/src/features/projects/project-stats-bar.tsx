import { useQuery } from "@tanstack/react-query";
import { Clock } from "lucide-react";
import { api } from "@/api/client";
import type { ProjectStats } from "@clutter/types";

function formatDuration(secs: number): string {
  if (secs === 0) return "";
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `${mins}m`;
  const hours = Math.floor(mins / 60);
  return `${hours}h ${mins % 60}m`;
}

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
    <div className="flex gap-4 text-sm flex-wrap">
      <span className="text-muted-foreground">{stats.tasks_open} open</span>
      <span className="text-warning">{stats.tasks_active} active</span>
      <span className="text-success">{stats.tasks_done} done</span>
      <span className="text-destructive">{stats.tasks_failed} failed</span>
      {stats.knowledge_count > 0 && (
        <span className="text-primary">{stats.knowledge_count} knowledge</span>
      )}
      {stats.avg_duration_secs > 0 && (
        <span className="inline-flex items-center gap-1 text-muted-foreground">
          <Clock className="w-3 h-3" />
          avg {formatDuration(stats.avg_duration_secs)}/task
        </span>
      )}
      {stats.total_duration_secs > 0 && (
        <span className="text-muted-foreground">
          {formatDuration(stats.total_duration_secs)} total
        </span>
      )}
      <span className="text-muted-foreground ml-auto">{stats.tasks_total} tasks</span>
    </div>
  );
}
