import { FolderOpen, Bot, Brain, Server, AlertTriangle, Plus } from "lucide-react";
import { cn } from "@clutter/ui";
import { useProjects } from "@/hooks/use-projects";

export type DesktopView = "project" | "agents" | "knowledge" | "system" | "failures";

interface SidebarNavProps {
  activeView: DesktopView;
  selectedProjectId: string | null;
  agentCount: number;
  failureCount: number;
  onChangeView: (view: DesktopView) => void;
  onSelectProject: (id: string | null) => void;
  onNewProject: () => void;
}

function NavItem({
  icon: Icon,
  label,
  count,
  active,
  onClick,
  variant,
}: {
  icon: typeof Bot;
  label: string;
  count?: number;
  active: boolean;
  onClick: () => void;
  variant?: "destructive";
}) {
  return (
    <button
      onClick={onClick}
      className={cn(
        "flex items-center gap-2 w-full px-3 py-2 rounded-lg text-sm font-medium transition-colors cursor-pointer min-h-[36px]",
        active
          ? "bg-accent text-foreground"
          : "text-muted-foreground hover:text-foreground hover:bg-accent/50",
        variant === "destructive" && !active && "text-destructive/70 hover:text-destructive",
      )}
    >
      <Icon className="w-4 h-4 shrink-0" />
      <span className="truncate">{label}</span>
      {count !== undefined && count > 0 && (
        <span className="ml-auto text-xs bg-muted rounded-full px-1.5 py-0.5">{count}</span>
      )}
    </button>
  );
}

export function SidebarNav({
  activeView,
  selectedProjectId,
  agentCount,
  failureCount,
  onChangeView,
  onSelectProject,
  onNewProject,
}: SidebarNavProps) {
  const projects = useProjects();

  return (
    <div className="w-56 shrink-0 border-r h-[calc(100dvh-56px)] overflow-y-auto p-3 flex flex-col gap-1">
      {/* Projects section */}
      <div className="mb-2">
        <div className="flex items-center justify-between mb-1 px-1">
          <span className="text-[10px] uppercase tracking-widest text-muted-foreground font-medium">Projects</span>
          <button
            onClick={onNewProject}
            className="text-muted-foreground hover:text-foreground cursor-pointer"
          >
            <Plus className="w-3.5 h-3.5" />
          </button>
        </div>
        {projects.map((p) => (
          <button
            key={p.id}
            onClick={() => {
              onSelectProject(p.id);
              onChangeView("project");
            }}
            className={cn(
              "flex items-center gap-2 w-full px-3 py-1.5 rounded-lg text-sm transition-colors cursor-pointer",
              activeView === "project" && selectedProjectId === p.id
                ? "bg-primary text-primary-foreground"
                : "text-muted-foreground hover:text-foreground hover:bg-accent/50",
            )}
          >
            <FolderOpen className="w-3.5 h-3.5 shrink-0" />
            <span className="truncate">{p.name}</span>
          </button>
        ))}
        {projects.length === 0 && (
          <p className="text-xs text-muted-foreground px-3 py-1">No projects</p>
        )}
      </div>

      {/* Divider */}
      <div className="border-b my-1" />

      {/* Nav items */}
      <NavItem
        icon={Bot}
        label="Agents"
        count={agentCount}
        active={activeView === "agents"}
        onClick={() => onChangeView("agents")}
      />
      <NavItem
        icon={Brain}
        label="Knowledge"
        active={activeView === "knowledge"}
        onClick={() => onChangeView("knowledge")}
      />
      <NavItem
        icon={Server}
        label="System"
        active={activeView === "system"}
        onClick={() => onChangeView("system")}
      />
      {failureCount > 0 && (
        <NavItem
          icon={AlertTriangle}
          label="Failures"
          count={failureCount}
          active={activeView === "failures"}
          onClick={() => onChangeView("failures")}
          variant="destructive"
        />
      )}
    </div>
  );
}
