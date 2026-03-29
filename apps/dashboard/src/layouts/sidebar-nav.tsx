import { FolderOpen, Bot, Brain, Server, AlertTriangle, Plus, Bell, DollarSign } from "lucide-react";
import { cn } from "@clutter/ui";
import { useProjects } from "@/hooks/use-projects";

export type DesktopView = "project" | "agents" | "knowledge" | "system" | "failures" | "alerts" | "costs";

interface SidebarNavProps {
  activeView: DesktopView;
  selectedProjectId: string | null;
  agentCount: number;
  failureCount: number;
  alertCount: number;
  onChangeView: (view: DesktopView) => void;
  onSelectProject: (id: string | null) => void;
  onNewProject: () => void;
}

function NavItem({
  icon: Icon,
  label,
  count,
  active,
  pulse,
  onClick,
  variant,
}: {
  icon: typeof Bot;
  label: string;
  count?: number;
  active: boolean;
  pulse?: boolean;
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
      <div className="relative shrink-0">
        <Icon className="w-4 h-4" />
        {pulse && (
          <span className="absolute -top-0.5 -right-0.5 w-2 h-2 bg-success rounded-full animate-pulse" />
        )}
      </div>
      <span className="truncate">{label}</span>
      {count !== undefined && count > 0 && (
        <span
          className={cn(
            "ml-auto text-xs rounded-full px-1.5 py-0.5",
            variant === "destructive" ? "bg-red-950/60 text-destructive" : "bg-muted",
          )}
        >
          {count}
        </span>
      )}
    </button>
  );
}

export function SidebarNav({
  activeView,
  selectedProjectId,
  agentCount,
  failureCount,
  alertCount,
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
          <span className="text-[10px] uppercase tracking-widest text-muted-foreground font-medium">
            Projects
          </span>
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

      <div className="border-b my-1" />

      <NavItem
        icon={Bot}
        label="Agents"
        count={agentCount}
        pulse={agentCount > 0}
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
        icon={Bell}
        label="Alerts"
        count={alertCount}
        active={activeView === "alerts"}
        onClick={() => onChangeView("alerts")}
        variant={alertCount > 0 ? "destructive" : undefined}
      />
      <NavItem
        icon={DollarSign}
        label="Costs"
        active={activeView === "costs"}
        onClick={() => onChangeView("costs")}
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
