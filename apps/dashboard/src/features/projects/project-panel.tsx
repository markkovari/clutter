import { useState } from "react";
import { Plus } from "lucide-react";
import { Button } from "@clutter/ui";
import type { Task } from "@clutter/types";
import { useProjects, useCreateProject, useDeleteProject } from "@/hooks/use-projects";
import { ProjectCard } from "./project-card";
import { ProjectForm } from "./project-form";
import { ProjectTasks } from "./project-tasks";

interface ProjectPanelProps {
  onOpenTask: (task: Task) => void;
  selectedTaskId: string | null;
}

export function ProjectPanel({ onOpenTask, selectedTaskId }: ProjectPanelProps) {
  const projects = useProjects();
  const [selectedProject, setSelectedProject] = useState<string | null>(null);
  const [showCreate, setShowCreate] = useState(false);

  const createProject = useCreateProject(() => setShowCreate(false));
  const deleteProject = useDeleteProject(() => setSelectedProject(null));

  const project = projects.find((p) => p.id === selectedProject);

  return (
    <div>
      <div className="flex items-center justify-between mb-3">
        <h2 className="text-xs uppercase tracking-widest text-muted-foreground">
          Projects ({projects.length})
        </h2>
        <Button variant="secondary" size="sm" onClick={() => setShowCreate(!showCreate)}>
          <Plus className="w-4 h-4 mr-1" />
          {showCreate ? "Cancel" : "New"}
        </Button>
      </div>

      {showCreate && (
        <ProjectForm
          onSubmit={(name, repoUrl, description) =>
            createProject.mutate({ name, repoUrl, description })
          }
          onCancel={() => setShowCreate(false)}
          isPending={createProject.isPending}
          error={createProject.isError ? String(createProject.error) : null}
        />
      )}

      <div className="space-y-2 mb-4">
        {projects.map((p) => (
          <ProjectCard
            key={p.id}
            project={p}
            selected={selectedProject === p.id}
            onClick={() => setSelectedProject(selectedProject === p.id ? null : p.id)}
          />
        ))}
        {projects.length === 0 && !showCreate && (
          <p className="text-muted-foreground text-sm">No projects yet. Create one to group tasks.</p>
        )}
      </div>

      {project && (
        <ProjectTasks
          project={project}
          selectedTaskId={selectedTaskId}
          onOpenTask={onOpenTask}
          onDelete={() => {
            if (project.id && confirm(`Delete project "${project.name}"?`)) {
              deleteProject.mutate(project.id);
            }
          }}
        />
      )}
    </div>
  );
}
