import { useState } from "react";
import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { Plus, FolderOpen, Trash2, ExternalLink, ChevronRight } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Card, CardContent } from "@/components/ui/card";
import { StatusBadge } from "@/components/ui/badge";
import { api } from "@/lib/api";
import { cn } from "@/lib/utils";
import type { Project, Task } from "@/lib/types";

interface Props {
  onOpenTask: (task: Task) => void;
  selectedTaskId: string | null;
}

export function ProjectPanel({ onOpenTask, selectedTaskId }: Props) {
  const qc = useQueryClient();
  const { data: projects = [] } = useQuery({ queryKey: ["projects"], queryFn: api.projects.list });
  const [selectedProject, setSelectedProject] = useState<string | null>(null);
  const [showCreate, setShowCreate] = useState(false);
  const [name, setName] = useState("");
  const [repoUrl, setRepoUrl] = useState("");
  const [description, setDescription] = useState("");
  const [newTaskDesc, setNewTaskDesc] = useState("");

  const createProject = useMutation({
    mutationFn: () => api.projects.create(name.trim(), repoUrl.trim(), description.trim() || undefined),
    onSuccess: () => {
      setName("");
      setRepoUrl("");
      setDescription("");
      setShowCreate(false);
      qc.invalidateQueries({ queryKey: ["projects"] });
    },
  });

  const deleteProject = useMutation({
    mutationFn: (id: string) => api.projects.delete(id),
    onSuccess: () => {
      setSelectedProject(null);
      qc.invalidateQueries({ queryKey: ["projects"] });
    },
  });

  const project = projects.find((p) => p.id === selectedProject);

  return (
    <div>
      <div className="flex items-center justify-between mb-3">
        <h2 className="text-xs uppercase tracking-widest text-muted-foreground">
          Projects ({projects.length})
        </h2>
        <Button variant="secondary" size="sm" onClick={() => setShowCreate(!showCreate)}>
          <Plus className="w-4 h-4 mr-1" />{showCreate ? "Cancel" : "New"}
        </Button>
      </div>

      {showCreate && (
        <Card className="mb-4">
          <CardContent className="p-4 space-y-2">
            <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="Project name" />
            <Input value={repoUrl} onChange={(e) => setRepoUrl(e.target.value)} placeholder="Repository URL" />
            <Input value={description} onChange={(e) => setDescription(e.target.value)} placeholder="Description (optional)" />
            <Button
              onClick={() => createProject.mutate()}
              disabled={!name.trim() || !repoUrl.trim() || createProject.isPending}
              className="w-full"
            >
              Create Project
            </Button>
            {createProject.isError && <p className="text-destructive text-sm">{String(createProject.error)}</p>}
          </CardContent>
        </Card>
      )}

      {/* Project list */}
      <div className="space-y-2 mb-4">
        {projects.map((p) => (
          <Card
            key={p.id}
            className={cn(
              "cursor-pointer hover:border-primary/50 transition-colors",
              selectedProject === p.id && "border-primary"
            )}
            onClick={() => setSelectedProject(selectedProject === p.id ? null : p.id)}
          >
            <CardContent className="p-3">
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 min-w-0">
                  <FolderOpen className="w-4 h-4 text-primary shrink-0" />
                  <span className="font-bold text-base truncate">{p.name}</span>
                </div>
                <ChevronRight className={cn(
                  "w-4 h-4 text-muted-foreground transition-transform shrink-0",
                  selectedProject === p.id && "rotate-90"
                )} />
              </div>
              <a
                href={p.repo_url} target="_blank" rel="noreferrer"
                onClick={(e) => e.stopPropagation()}
                className="text-xs text-primary hover:underline mt-1 inline-flex items-center gap-1 break-all"
              >
                {p.repo_url.replace("https://github.com/", "")}
                <ExternalLink className="w-3 h-3 shrink-0" />
              </a>
              {p.description && (
                <p className="text-xs text-muted-foreground mt-1">{p.description}</p>
              )}
            </CardContent>
          </Card>
        ))}
        {projects.length === 0 && !showCreate && (
          <p className="text-muted-foreground text-sm">No projects yet. Create one to group tasks.</p>
        )}
      </div>

      {/* Expanded project: tasks */}
      {project && (
        <ProjectTasks
          project={project}
          newTaskDesc={newTaskDesc}
          setNewTaskDesc={setNewTaskDesc}
          onOpenTask={onOpenTask}
          selectedTaskId={selectedTaskId}
          onDelete={() => { if (project.id && confirm(`Delete project "${project.name}"?`)) deleteProject.mutate(project.id); }}
        />
      )}
    </div>
  );
}

function ProjectTasks({
  project,
  newTaskDesc,
  setNewTaskDesc,
  onOpenTask,
  selectedTaskId,
  onDelete,
}: {
  project: Project;
  newTaskDesc: string;
  setNewTaskDesc: (v: string) => void;
  onOpenTask: (task: Task) => void;
  selectedTaskId: string | null;
  onDelete: () => void;
}) {
  const qc = useQueryClient();
  const { data: tasks = [] } = useQuery({
    queryKey: ["project-tasks", project.id],
    queryFn: () => api.projects.tasks(project.id!),
    enabled: !!project.id,
  });

  const addTask = useMutation({
    mutationFn: () => api.projects.createTask(project.id!, newTaskDesc.trim()),
    onSuccess: () => {
      setNewTaskDesc("");
      qc.invalidateQueries({ queryKey: ["project-tasks", project.id] });
      qc.invalidateQueries({ queryKey: ["tasks"] });
    },
  });

  return (
    <div>
      <div className="flex items-center justify-between mb-2">
        <h3 className="text-xs uppercase tracking-widest text-muted-foreground">
          {project.name} — Tasks ({tasks.length})
        </h3>
        <Button variant="destructive" size="sm" className="h-7 px-2 text-xs" onClick={onDelete}>
          <Trash2 className="w-3 h-3 mr-1" />Delete Project
        </Button>
      </div>

      {/* Add task to project */}
      <form
        onSubmit={(e) => { e.preventDefault(); if (newTaskDesc.trim()) addTask.mutate(); }}
        className="flex gap-2 mb-3"
      >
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

      {/* Task list */}
      <div className="space-y-2">
        {tasks.map((t, i) => (
          <Card
            key={t.id ?? i}
            className={cn(
              "cursor-pointer hover:border-primary/50 transition-colors",
              selectedTaskId === t.id && "border-primary"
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
                <a href={t.pr_url} target="_blank" rel="noreferrer"
                  onClick={(e) => e.stopPropagation()}
                  className="text-xs text-success hover:underline mt-1 block">
                  PR link
                </a>
              )}
            </CardContent>
          </Card>
        ))}
        {tasks.length === 0 && (
          <p className="text-muted-foreground text-sm">No tasks in this project yet.</p>
        )}
      </div>
    </div>
  );
}
