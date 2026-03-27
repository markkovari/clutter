import { Card, CardContent } from "@clutter/ui";
import type { PipelineEvent } from "@clutter/types";

interface FailureListProps {
  failures: PipelineEvent[];
}

export function FailureList({ failures }: FailureListProps) {
  return (
    <div>
      <h2 className="text-xs uppercase tracking-widest text-destructive mb-3">
        Recent Failures (24h) -- {failures.length}
      </h2>
      {failures.length === 0 ? (
        <p className="text-muted-foreground text-sm">No recent failures.</p>
      ) : (
        <div className="space-y-2">
          {failures.map((ev, i) => (
            <Card key={i}>
              <CardContent className="p-3">
                <div className="flex justify-between items-center mb-1">
                  <span className="text-sm text-muted-foreground">{ev.agent_id}</span>
                  <span className="text-xs text-muted-foreground">
                    {new Date(ev.timestamp).toLocaleTimeString()}
                  </span>
                </div>
                <p className="text-sm">{ev.stage}</p>
                {ev.error && <p className="text-sm text-destructive mt-1 break-words">{ev.error}</p>}
              </CardContent>
            </Card>
          ))}
        </div>
      )}
    </div>
  );
}
