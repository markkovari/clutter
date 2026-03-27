import { useState } from "react";
import { Plus, FolderOpen, Trash2, ExternalLink } from "lucide-react";
import { Button, Card, CardContent, cn } from "@clutter/ui";
import { useProjects, useCreateProject, useDeleteProject } from "@/hooks/use-projects";
import { ProjectForm } from "./project-form";

interface ProjectSwitcherProps {
  selectedProjectId: string | null;
  onSelectProject: (id: string | null) => void;
}

export function ProjectSwitcher({ selectedProjectId, onSelectProject }: ProjectSwitcherProps) {
  const projects = useProjects();
  const [showCreate, setShowCreate] = useState(false);

  const createProject = useCreateProject(() => setShowCreate(false));
  const deleteProject = useDeleteProject(() => onSelectProject(null));

  const selectedProject = projects.find((p) => p.id === selectedProjectId);

  return (
    <div>
      {/* Tab-style project switcher */}
      <div className="flex items-center gap-2 mb-4 overflow-x-auto pb-1">
        <div className="flex gap-1.5 flex-1 min-w-0">
          {projects.map((p) => (
            <button
              key={p.id}
              onClick={() => onSelectProject(p.id)}
              className={cn(
                "flex items-center gap-1.5 px-3 py-2 rounded-lg text-sm font-medium whitespace-nowrap transition-colors cursor-pointer min-h-[44px]",
                selectedProjectId === p.id
                  ? "bg-primary text-primary-foreground"
                  : "bg-muted text-muted-foreground hover:text-foreground hover:bg-accent",
              )}
            >
              <FolderOpen className="w-3.5 h-3.5 shrink-0" />
              {p.name}
            </button>
          ))}
        </div>
        <Button
          variant="secondary"
          size="sm"
          className="shrink-0"
          onClick={() => setShowCreate(!showCreate)}
        >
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

      {/* Selected project info bar */}
      {selectedProject && (
        <div className="flex items-center justify-between gap-3 mb-4 pb-3 border-b">
          <div className="min-w-0">
            <h2 className="text-lg md:text-xl font-bold truncate">{selectedProject.name}</h2>
            <div className="flex items-center gap-3 mt-0.5">
              <a
                href={selectedProject.repo_url}
                target="_blank"
                rel="noreferrer"
                className="text-xs text-primary hover:underline inline-flex items-center gap-1 break-all"
              >
                {selectedProject.repo_url.replace("https://github.com/", "")}
                <ExternalLink className="w-3 h-3 shrink-0" />
              </a>
              {selectedProject.description && (
                <span className="text-xs text-muted-foreground hidden md:inline">{selectedProject.description}</span>
              )}
            </div>
          </div>
          <Button
            variant="destructive"
            size="sm"
            className="shrink-0 h-8 px-2 text-xs"
            onClick={() => {
              if (selectedProject.id && confirm(`Delete project "${selectedProject.name}"?`)) {
                deleteProject.mutate(selectedProject.id);
              }
            }}
          >
            <Trash2 className="w-3 h-3 mr-1" />
            Delete
          </Button>
        </div>
      )}

      {projects.length === 0 && !showCreate && (
        <Card>
          <CardContent className="p-6 text-center">
            <FolderOpen className="w-8 h-8 text-muted-foreground mx-auto mb-2" />
            <p className="text-muted-foreground text-sm">No projects yet. Create one to get started.</p>
          </CardContent>
        </Card>
      )}
    </div>
  );
}
