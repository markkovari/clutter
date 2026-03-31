import { RefreshCw } from "lucide-react";
import { Button, cn } from "@clutter/ui";

interface DashboardHeaderProps {
  wsStatus: "connecting" | "open" | "closed";
  isLoading: boolean;
  isMobile: boolean;
  onRefresh: () => void;
}

export function DashboardHeader({ wsStatus, isLoading, isMobile, onRefresh }: DashboardHeaderProps) {
  return (
    <div className={cn("flex justify-between border-b pb-3 mb-4 md:mb-6", isMobile ? "flex-col gap-2" : "items-center")}>
      <div className="flex items-center gap-3">
        <img src="/bobcats-logo.jpg" alt="Bobcats Coding logo" className="w-8 h-8 md:w-10 md:h-10 rounded-md" />
        <h1 className="text-lg md:text-2xl font-bold text-foreground">Clutter Dashboard</h1>
      </div>
      <div className="flex gap-3 items-center flex-wrap">
        <span
          className={cn(
            "w-2.5 h-2.5 rounded-full",
            wsStatus === "open" ? "bg-success" : wsStatus === "connecting" ? "bg-warning" : "bg-destructive",
          )}
        />
        <span className="text-sm text-muted-foreground">
          {wsStatus === "open" ? "live" : wsStatus === "connecting" ? "connecting..." : "disconnected"}
        </span>
        <span className="text-sm text-muted-foreground">{isLoading ? "refreshing..." : ""}</span>
        <Button variant="secondary" size="sm" onClick={onRefresh}>
          <RefreshCw className="w-4 h-4" />
        </Button>
      </div>
    </div>
  );
}
