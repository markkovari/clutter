import { Skull } from "lucide-react";
import { Button, Card, CardContent, StatusBadge, cn } from "@clutter/ui";
import type { AgentStatusEvent, PipelineEvent } from "@clutter/types";
import { PipelineProgress } from "./pipeline-progress";

interface AgentCardProps {
  agentId: string;
  status: AgentStatusEvent | undefined;
  turnCount: number;
  pipelineEvents: PipelineEvent[];
  selected: boolean;
  onSelect: () => void;
  onKill: () => void;
}

export function AgentCard({
  agentId,
  status,
  turnCount,
  pipelineEvents,
  selected,
  onSelect,
  onKill,
}: AgentCardProps) {
  const isActive = ["running", "in_progress", "claimed"].includes(status?.status ?? "");

  return (
    <Card
      className={cn("cursor-pointer hover:border-primary/50 transition-colors", selected && "border-primary")}
      onClick={onSelect}
    >
      <CardContent className="p-3 md:p-4">
        <div className="flex justify-between items-center gap-2">
          <span className="font-bold text-sm md:text-base">{agentId}</span>
          <div className="flex gap-2 items-center">
            <StatusBadge status={status?.status ?? "idle"} />
            {isActive && (
              <Button
                onClick={(e) => {
                  e.stopPropagation();
                  onKill();
                }}
                variant="destructive"
                size="sm"
                className="h-7 px-2 text-xs"
              >
                <Skull className="w-3 h-3 mr-1" />
                Kill
              </Button>
            )}
          </div>
        </div>
        {status?.current_step && (
          <p className="text-xs text-muted-foreground mt-1 truncate">{status.current_step}</p>
        )}
        <PipelineProgress events={pipelineEvents} />
        <p className="text-xs text-muted-foreground mt-1">
          {turnCount} turn{turnCount !== 1 ? "s" : ""}
          {status?.iteration ? ` · iteration ${status.iteration}` : ""}
        </p>
      </CardContent>
    </Card>
  );
}
