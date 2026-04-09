import { Card, CardContent, CardHeader, CardTitle } from "@clutter/ui";
import type { StatsResponse } from "@clutter/types";

interface FailureStagesProps {
  stats: StatsResponse;
}

export function FailureStages({ stats }: FailureStagesProps) {
  const stages = [...stats.failure_stages].sort((a, b) => b.count - a.count);

  if (stages.length === 0) return null;

  const maxCount = stages[0]?.count ?? 1;

  return (
    <Card>
      <CardHeader>
        <CardTitle>Failure Stages</CardTitle>
      </CardHeader>
      <CardContent>
        <div className="space-y-3">
          {stages.map(({ stage, count }) => (
            <div key={stage}>
              <div className="flex items-center justify-between mb-1">
                <span className="text-sm font-medium">{stage}</span>
                <span className="text-sm font-bold text-destructive">{count}</span>
              </div>
              <div className="h-2 rounded-full bg-muted overflow-hidden">
                <div
                  className="h-full rounded-full bg-destructive/70 transition-all"
                  style={{ width: `${(count / maxCount) * 100}%` }}
                />
              </div>
            </div>
          ))}
        </div>
      </CardContent>
    </Card>
  );
}
