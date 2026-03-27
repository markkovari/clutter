import { useState } from "react";
import { Plus, Trash2, ChevronRight } from "lucide-react";
import { Button, Input, Card, CardContent, StatusBadge, cn } from "@clutter/ui";
import { STATUS_GROUPS } from "@clutter/types";
import type { Project, Task } from "@clutter/types";
import { useProjectTasks, useAddProjectTask, useCollapsibleGroups } from "@/hooks/use-projects";

interface ProjectTasksProps {
  project: Project;
  selectedTaskId: string | null;
  onOpenTask: (task: Task) => void;
  onDelete: () => void;
}

function groupColorClass(key: string): string {
  if (key === "done") return "text-success";
  if (key === "failed") return "text-destructive";
  if (key === "active") return "text-warning";
  return "text-muted-foreground";
}

export function ProjectTasks({ project, selectedTaskId, onOpenTask, onDelete }: ProjectTasksProps) {
  const tasks = useProjectTasks(project.id);
  const addTask = useAddProjectTask(project.id);
  const { collapsed, toggle } = useCollapsibleGroups();
  const [newTaskDesc, setNewTaskDesc] = useState("");

  function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!newTaskDesc.trim()) return;
    addTask.mutate(newTaskDesc.trim(), {
      onSuccess: () => setNewTaskDesc(""),
    });
  }

  return (
    <div>
      <div className="flex items-center justify-between mb-2">
        <h3 className="text-xs uppercase tracking-widest text-muted-foreground">
          {project.name} — Tasks ({tasks.length})
        </h3>
        <Button variant="destructive" size="sm" className="h-7 px-2 text-xs" onClick={onDelete}>
          <Trash2 className="w-3 h-3 mr-1" />
          Delete Project
        </Button>
      </div>

      <form onSubmit={handleSubmit} className="flex gap-2 mb-3">
        <Input
          value={newTaskDesc}
          onChange={(e) => setNewTaskDesc(e.target.value)}
          placeholder="Add task to this project..."
          className="flex-1"
        />
        <Button type="submit" disabled={!newTaskDesc.trim() || addTask.isPending}>
          <Plus className="w-4 h-4" />
        </Button>
      </form>
      {addTask.isError && <p className="text-destructive text-sm mb-2">{String(addTask.error)}</p>}

      {tasks.length === 0 ? (
        <p className="text-muted-foreground text-sm">No tasks in this project yet.</p>
      ) : (
        <div className="space-y-3">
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
                  <ChevronRight className={cn("w-3 h-3 transition-transform", !isCollapsed && "rotate-90")} />
                  {label} ({groupTasks.length})
                </button>
                {!isCollapsed && (
                  <div className="space-y-2">
                    {groupTasks.map((t, i) => (
                      <Card
                        key={t.id ?? i}
                        className={cn(
                          "cursor-pointer hover:border-primary/50 transition-colors",
                          selectedTaskId === t.id && "border-primary",
                        )}
                        onClick={() => onOpenTask(t)}
                      >
                        <CardContent className="p-3">
                          <div className="flex justify-between items-center mb-1">
                            <StatusBadge status={t.status} />
                            {t.claimed_by && <span className="text-xs text-muted-foreground">{t.claimed_by}</span>}
                          </div>
                          <p className="text-sm font-medium break-words">{t.description}</p>
                          {t.pr_url && (
                            <a
                              href={t.pr_url}
                              target="_blank"
                              rel="noreferrer"
                              onClick={(e) => e.stopPropagation()}
                              className="text-xs text-success hover:underline mt-1 block"
                            >
                              PR link
                            </a>
                          )}
                        </CardContent>
                      </Card>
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
