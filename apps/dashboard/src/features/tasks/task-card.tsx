import { ExternalLink, Zap } from "lucide-react";
import { Card, CardContent, StatusBadge, cn } from "@clutter/ui";
import type { Task } from "@clutter/types";

interface TaskCardProps {
  task: Task;
  selected: boolean;
  onClick: () => void;
}

export function TaskCard({ task, selected, onClick }: TaskCardProps) {
  return (
    <Card
      className={cn(
        "cursor-pointer hover:border-primary/50 transition-colors",
        selected && "border-primary",
      )}
      onClick={onClick}
    >
      <CardContent className="p-3 md:p-4">
        <div className="flex justify-between items-center mb-1">
          <StatusBadge status={task.status} />
          <div className="flex items-center gap-2">
            {task.max_turns > 0 && (
              <span className="inline-flex items-center gap-0.5 text-xs text-warning">
                <Zap className="w-3 h-3" />{task.max_turns} turns
              </span>
            )}
            {task.claimed_by && (
              <span className="text-xs text-muted-foreground">{task.claimed_by}</span>
            )}
          </div>
        </div>
        <p className="text-sm md:text-base font-medium break-words">{task.description}</p>
        {task.repo_url && (
          <a
            href={task.repo_url}
            target="_blank"
            rel="noreferrer"
            onClick={(e) => e.stopPropagation()}
            className="text-xs text-primary break-all hover:underline mt-1 inline-flex items-center gap-1"
          >
            {task.repo_url.replace("https://github.com/", "")}
            <ExternalLink className="w-3 h-3" />
          </a>
        )}
        {task.pr_url && (
          <a
            href={task.pr_url}
            target="_blank"
            rel="noreferrer"
            onClick={(e) => e.stopPropagation()}
            className="text-xs text-success hover:underline block mt-1"
          >
            PR link
          </a>
        )}
      </CardContent>
    </Card>
  );
}
