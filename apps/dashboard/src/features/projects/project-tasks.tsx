import { useState } from "react";
import { Plus, ChevronRight } from "lucide-react";
import { Button, Input, cn } from "@clutter/ui";
import { STATUS_GROUPS } from "@clutter/types";
import type { Task } from "@clutter/types";
import { useProjectTasks, useAddProjectTask, useCollapsibleGroups } from "@/hooks/use-projects";
import { TaskCard } from "@/features/tasks/task-card";

interface ProjectTasksProps {
  projectId: string;
  selectedTaskId: string | null;
  onOpenTask: (task: Task) => void;
}

function groupColorClass(key: string): string {
  if (key === "done") return "text-success";
  if (key === "failed") return "text-destructive";
  if (key === "active") return "text-warning";
  return "text-muted-foreground";
}

export function ProjectTasks({ projectId, selectedTaskId, onOpenTask }: ProjectTasksProps) {
  const tasks = useProjectTasks(projectId);
  const addTask = useAddProjectTask(projectId);
  const { collapsed, toggle } = useCollapsibleGroups();
  const [newTaskDesc, setNewTaskDesc] = useState("");

  function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!newTaskDesc.trim()) return;
    addTask.mutate(newTaskDesc.trim(), {
      onSuccess: () => setNewTaskDesc(""),
    });
  }

  const counts = {
    open: tasks.filter((t) => t.status === "open").length,
    active: tasks.filter((t) => ["claimed", "in_progress"].includes(t.status)).length,
    done: tasks.filter((t) => t.status === "done").length,
    failed: tasks.filter((t) => t.status === "failed").length,
  };

  return (
    <div>
      {/* Counts bar */}
      <div className="flex gap-4 mb-4 text-sm">
        <span className="text-muted-foreground">{counts.open} open</span>
        <span className="text-warning">{counts.active} active</span>
        <span className="text-success">{counts.done} done</span>
        <span className="text-destructive">{counts.failed} failed</span>
        <span className="text-muted-foreground ml-auto">{tasks.length} total</span>
      </div>

      {/* Add task form */}
      <form onSubmit={handleSubmit} className="flex gap-2 mb-4">
        <Input
          value={newTaskDesc}
          onChange={(e) => setNewTaskDesc(e.target.value)}
          placeholder="Add a task..."
          className="flex-1"
        />
        <Button type="submit" disabled={!newTaskDesc.trim() || addTask.isPending}>
          <Plus className="w-4 h-4 mr-1" />
          Add
        </Button>
      </form>
      {addTask.isError && <p className="text-destructive text-sm mb-2">{String(addTask.error)}</p>}

      {/* Grouped task list */}
      {tasks.length === 0 ? (
        <p className="text-muted-foreground text-sm">No tasks in this project yet.</p>
      ) : (
        <div className="space-y-4">
          {STATUS_GROUPS.map(({ key, label, statuses }) => {
            const groupTasks = tasks.filter((t) => statuses.includes(t.status));
            if (groupTasks.length === 0) return null;
            const isCollapsed = collapsed.has(key);
            return (
              <div key={key}>
                <button
                  onClick={() => toggle(key)}
                  className={cn(
                    "flex items-center gap-2 w-full text-left mb-2 py-1 cursor-pointer",
                    "text-xs uppercase tracking-widest font-medium",
                    groupColorClass(key),
                  )}
                >
                  <ChevronRight className={cn("w-3.5 h-3.5 transition-transform", !isCollapsed && "rotate-90")} />
                  {label} ({groupTasks.length})
                </button>
                {!isCollapsed && (
                  <div className="space-y-2">
                    {groupTasks.map((t, i) => (
                      <TaskCard
                        key={t.id ?? i}
                        task={t}
                        selected={selectedTaskId === t.id}
                        onClick={() => onOpenTask(t)}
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
