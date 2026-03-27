import { ChevronRight } from "lucide-react";
import { cn } from "@clutter/ui";
import { TaskCard } from "./task-card";
import { TaskForm } from "./task-form";
import type { Task } from "@clutter/types";
import { STATUS_GROUPS } from "@clutter/types";

interface TaskListProps {
  tasks: Task[];
  selectedTaskId: string | null;
  collapsedGroups: Set<string>;
  onToggleGroup: (group: string) => void;
  onSelectTask: (task: Task) => void;
  onAddTask: (description: string, repoUrl?: string) => void;
  addTaskPending: boolean;
  addTaskError: string | null;
}

function groupColorClass(key: string): string {
  if (key === "done") return "text-success";
  if (key === "failed") return "text-destructive";
  if (key === "active") return "text-warning";
  return "text-muted-foreground";
}

export function TaskList({
  tasks,
  selectedTaskId,
  collapsedGroups,
  onToggleGroup,
  onSelectTask,
  onAddTask,
  addTaskPending,
  addTaskError,
}: TaskListProps) {
  return (
    <div>
      <h2 className="text-xs uppercase tracking-widest text-muted-foreground mb-3">
        Task Queue ({tasks.length})
      </h2>

      <TaskForm onSubmit={onAddTask} isPending={addTaskPending} error={addTaskError} />

      {tasks.length === 0 ? (
        <p className="text-muted-foreground text-sm">No tasks yet.</p>
      ) : (
        <div className="space-y-4">
          {STATUS_GROUPS.map(({ key, label, statuses }) => {
            const groupTasks = tasks.filter((t) => statuses.includes(t.status));
            if (groupTasks.length === 0) return null;
            const isCollapsed = collapsedGroups.has(key);
            return (
              <div key={key}>
                <button
                  onClick={() => onToggleGroup(key)}
                  className={cn(
                    "flex items-center gap-2 w-full text-left mb-2 py-1 cursor-pointer",
                    "text-xs uppercase tracking-widest font-medium",
                    groupColorClass(key),
                  )}
                >
                  <ChevronRight
                    className={cn("w-3.5 h-3.5 transition-transform", !isCollapsed && "rotate-90")}
                  />
                  {label} ({groupTasks.length})
                </button>
                {!isCollapsed && (
                  <div className="space-y-2">
                    {groupTasks.map((t, i) => (
                      <TaskCard
                        key={t.id ?? i}
                        task={t}
                        selected={selectedTaskId === t.id}
                        onClick={() => onSelectTask(t)}
                      />
                    ))}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
