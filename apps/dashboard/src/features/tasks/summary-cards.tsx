import { Card, CardContent, cn } from "@clutter/ui";
import type { TaskCounts, StatsResponse } from "@clutter/types";

interface SummaryCardsProps {
  counts: TaskCounts;
  stats?: StatsResponse;
}

const CARDS: { label: string; key: keyof TaskCounts; colorClass: string }[] = [
  { label: "Open", key: "open", colorClass: "text-muted-foreground" },
  { label: "Active", key: "active", colorClass: "text-warning" },
  { label: "Done", key: "done", colorClass: "text-success" },
  { label: "Failed", key: "failed", colorClass: "text-destructive" },
];

function formatDuration(secs: number): string {
  if (secs === 0) return "0s";
  if (secs < 60) return `${Math.round(secs)}s`;
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `${mins}m ${Math.round(secs % 60)}s`;
  const hours = Math.floor(mins / 60);
  return `${hours}h ${mins % 60}m`;
}

function successRateColor(rate: number): string {
  if (rate > 80) return "text-success";
  if (rate > 50) return "text-warning";
  return "text-destructive";
}

export function SummaryCards({ counts, stats }: SummaryCardsProps) {
  return (
    <div className="grid grid-cols-2 md:grid-cols-3 lg:grid-cols-6 gap-3 md:gap-4 mb-4 md:mb-8">
      {CARDS.map(({ label, key, colorClass }) => (
        <Card key={key} className="text-center">
          <CardContent className="p-4 md:p-6">
            <div className={cn("text-3xl md:text-4xl font-bold", colorClass)}>
              {counts[key]}
            </div>
            <div className="text-sm text-muted-foreground mt-1">{label}</div>
          </CardContent>
        </Card>
      ))}
      {stats && (
        <>
          <Card className="text-center">
            <CardContent className="p-4 md:p-6">
              <div className={cn("text-3xl md:text-4xl font-bold", successRateColor(stats.success_rate_24h))}>
                {Math.round(stats.success_rate_24h)}%
              </div>
              <div className="text-sm text-muted-foreground mt-1">Success (24h)</div>
            </CardContent>
          </Card>
          <Card className="text-center">
            <CardContent className="p-4 md:p-6">
              <div className="text-3xl md:text-4xl font-bold text-primary">
                {formatDuration(stats.avg_duration_secs)}
              </div>
              <div className="text-sm text-muted-foreground mt-1">Avg Duration</div>
            </CardContent>
          </Card>
        </>
      )}
    </div>
  );
}
