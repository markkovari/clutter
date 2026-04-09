import { Card, CardContent, Badge, cn } from "@clutter/ui";
import { ShieldCheck } from "lucide-react";
import { useAlerts } from "@/hooks/use-stats";

function severityVariant(severity: string) {
  if (severity === "critical") return "failed" as const;
  return "in_progress" as const;
}

function formatTimestamp(ts: string): string {
  const d = new Date(ts);
  const now = new Date();
  const diffMs = now.getTime() - d.getTime();
  const diffMins = Math.floor(diffMs / 60_000);
  if (diffMins < 1) return "just now";
  if (diffMins < 60) return `${diffMins}m ago`;
  const diffHours = Math.floor(diffMins / 60);
  if (diffHours < 24) return `${diffHours}h ago`;
  return d.toLocaleDateString();
}

export function AlertsPanel() {
  const { alerts, isLoading } = useAlerts();

  if (isLoading) {
    return <p className="text-muted-foreground text-sm py-4">Loading alerts...</p>;
  }

  return (
    <div>
      <h2 className="text-xs uppercase tracking-widest text-muted-foreground mb-3 font-medium">
        Alerts
      </h2>

      {alerts.length === 0 ? (
        <Card>
          <CardContent className="p-6 md:p-8 text-center">
            <ShieldCheck className="w-8 h-8 text-success mx-auto mb-2" />
            <p className="text-lg font-medium text-success">All systems nominal</p>
            <p className="text-sm text-muted-foreground mt-1">No alerts</p>
          </CardContent>
        </Card>
      ) : (
        <div className="space-y-2">
          {alerts.map((alert) => (
            <Card key={alert.id}>
              <CardContent className="p-3 md:p-4">
                <div className="flex items-start gap-3">
                  <Badge
                    variant={severityVariant(alert.severity)}
                    className={cn(
                      "shrink-0 mt-0.5 text-xs uppercase",
                      alert.severity === "critical" && "animate-pulse",
                    )}
                  >
                    {alert.severity}
                  </Badge>
                  <div className="flex-1 min-w-0">
                    <div className="flex items-center justify-between gap-2 mb-1">
                      <span className="text-sm font-bold truncate">
                        {alert.rule_name}
                      </span>
                      <span className="text-xs text-muted-foreground shrink-0">
                        {formatTimestamp(alert.fired_at)}
                      </span>
                    </div>
                    <p className="text-sm text-muted-foreground break-words">
                      {alert.message}
                    </p>
                  </div>
                </div>
              </CardContent>
            </Card>
          ))}
        </div>
      )}
    </div>
  );
}
