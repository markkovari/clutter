import { FolderOpen, ExternalLink, ChevronRight } from "lucide-react";
import { Card, CardContent, cn } from "@clutter/ui";
import type { Project } from "@clutter/types";

interface ProjectCardProps {
  project: Project;
  selected: boolean;
  onClick: () => void;
}

export function ProjectCard({ project, selected, onClick }: ProjectCardProps) {
  return (
    <Card
      className={cn("cursor-pointer hover:border-primary/50 transition-colors", selected && "border-primary")}
      onClick={onClick}
    >
      <CardContent className="p-3">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2 min-w-0">
            <FolderOpen className="w-4 h-4 text-primary shrink-0" />
            <span className="font-bold text-base truncate">{project.name}</span>
          </div>
          <ChevronRight
            className={cn("w-4 h-4 text-muted-foreground transition-transform shrink-0", selected && "rotate-90")}
          />
        </div>
        <a
          href={project.repo_url}
          target="_blank"
          rel="noreferrer"
          onClick={(e) => e.stopPropagation()}
          className="text-xs text-primary hover:underline mt-1 inline-flex items-center gap-1 break-all"
        >
          {project.repo_url.replace("https://github.com/", "")}
          <ExternalLink className="w-3 h-3 shrink-0" />
        </a>
        {project.description && <p className="text-xs text-muted-foreground mt-1">{project.description}</p>}
      </CardContent>
    </Card>
  );
}
