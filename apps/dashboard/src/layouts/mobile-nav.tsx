import { cn } from "@clutter/ui";

export type MobileView = "projects" | "tasks" | "agents" | "system" | "failures";

interface MobileNavProps {
  activeView: MobileView;
  taskCount: number;
  agentCount: number;
  failureCount: number;
  onChangeView: (view: MobileView) => void;
}

function NavTab({
  label,
  count,
  active,
  onClick,
}: {
  label: string;
  view?: MobileView;
  count?: number;
  active: boolean;
  onClick: () => void;
}) {
  return (
    <button
      onClick={onClick}
      className={cn(
        "flex-1 py-3 text-xs font-medium min-h-[44px] border-b-2 transition-colors cursor-pointer",
        active ? "text-foreground border-primary bg-card" : "text-muted-foreground border-transparent",
      )}
    >
      {label}
      {count !== undefined ? ` (${count})` : ""}
    </button>
  );
}

export function MobileNav({ activeView, taskCount, agentCount, failureCount, onChangeView }: MobileNavProps) {
  return (
    <div className="fixed bottom-0 left-0 right-0 flex bg-background border-t z-40">
      <NavTab label="Projects" view="projects" active={activeView === "projects"} onClick={() => onChangeView("projects")} />
      <NavTab label="Tasks" view="tasks" count={taskCount} active={activeView === "tasks"} onClick={() => onChangeView("tasks")} />
      <NavTab label="Agents" view="agents" count={agentCount} active={activeView === "agents"} onClick={() => onChangeView("agents")} />
      <NavTab label="System" view="system" active={activeView === "system"} onClick={() => onChangeView("system")} />
      <NavTab label="Fails" view="failures" count={failureCount} active={activeView === "failures"} onClick={() => onChangeView("failures")} />
    </div>
  );
}
