import { Card, CardContent, cn } from "@clutter/ui";
import type { TaskCounts } from "@clutter/types";

interface SummaryCardsProps {
  counts: TaskCounts;
}

const CARDS: { label: string; key: keyof TaskCounts; colorClass: string }[] = [
  { label: "Open", key: "open", colorClass: "text-muted-foreground" },
  { label: "Active", key: "active", colorClass: "text-warning" },
  { label: "Done", key: "done", colorClass: "text-success" },
  { label: "Failed", key: "failed", colorClass: "text-destructive" },
];

export function SummaryCards({ counts }: SummaryCardsProps) {
  return (
    <div className="grid grid-cols-2 md:grid-cols-4 gap-3 md:gap-4 mb-4 md:mb-8">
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
    </div>
  );
}
