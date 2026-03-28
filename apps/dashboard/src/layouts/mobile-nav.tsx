import { cn } from "@clutter/ui";

export type MobileView = "tasks" | "agents" | "knowledge" | "system" | "failures";

interface MobileNavProps {
  activeView: MobileView;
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

export function MobileNav({ activeView, agentCount, failureCount, onChangeView }: MobileNavProps) {
  return (
    <div className="fixed bottom-0 left-0 right-0 flex bg-background border-t z-40">
      <NavTab label="Tasks" active={activeView === "tasks"} onClick={() => onChangeView("tasks")} />
      <NavTab label="Agents" count={agentCount} active={activeView === "agents"} onClick={() => onChangeView("agents")} />
      <NavTab label="Knowledge" active={activeView === "knowledge"} onClick={() => onChangeView("knowledge")} />
      <NavTab label="System" active={activeView === "system"} onClick={() => onChangeView("system")} />
      <NavTab label="Fails" count={failureCount} active={activeView === "failures"} onClick={() => onChangeView("failures")} />
    </div>
  );
}
