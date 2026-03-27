import { useEffect, useRef } from "react";
import { Button, Card, CardContent, cn } from "@clutter/ui";
import type { ConversationTurn } from "@clutter/types";

interface AgentConversationProps {
  agentId: string;
  turns: ConversationTurn[];
  isMobile: boolean;
  onClear: () => void;
}

export function AgentConversation({ agentId, turns, isMobile, onClear }: AgentConversationProps) {
  const endRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    endRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [turns]);

  return (
    <div className="mt-4">
      <div className="flex justify-between items-center mb-2">
        <h3 className="text-xs uppercase tracking-widest text-muted-foreground">
          Conversation -- {agentId} ({turns.length} turns)
        </h3>
        <Button variant="secondary" size="sm" onClick={onClear}>
          Clear
        </Button>
      </div>
      <Card>
        <CardContent className={cn("p-4 overflow-y-auto space-y-3", isMobile ? "h-[50vh]" : "h-[400px]")}>
          {turns.length === 0 ? (
            <p className="text-sm text-muted-foreground">Turns appear here in real-time.</p>
          ) : (
            turns.map((turn, i) => (
              <div key={i} className={cn("flex flex-col", turn.role === "user" ? "items-end" : "items-start")}>
                <span className="text-xs text-muted-foreground mb-0.5">
                  {turn.role} · {new Date(turn.timestamp).toLocaleTimeString()}
                </span>
                <div
                  className={cn(
                    "border rounded-lg px-3 py-2 max-w-[95%] md:max-w-[80%] text-sm whitespace-pre-wrap break-words leading-relaxed",
                    turn.role === "user" ? "bg-blue-950/40" : turn.role === "assistant" ? "bg-accent" : "bg-muted",
                  )}
                >
                  {turn.content}
                </div>
              </div>
            ))
          )}
          <div ref={endRef} />
        </CardContent>
      </Card>
    </div>
  );
}
