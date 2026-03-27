import { Cpu, MemoryStick } from "lucide-react";
import { Card, CardContent, ProgressBar, cn } from "@clutter/ui";
import type { ResourceMetricsEvent } from "@clutter/types";

function usageColor(pct: number): string {
  if (pct >= 90) return "text-destructive";
  if (pct >= 70) return "text-warning";
  return "text-success";
}

interface ResourceMonitorProps {
  metrics: ResourceMetricsEvent | null;
  isMobile: boolean;
}

export function ResourceMonitor({ metrics, isMobile }: ResourceMonitorProps) {
  if (!metrics) {
    return (
      <div>
        <h2 className="text-xs uppercase tracking-widest text-muted-foreground mb-3">System Resources</h2>
        <p className="text-sm text-muted-foreground">Waiting for metrics...</p>
      </div>
    );
  }

  return (
    <div>
      <h2 className="text-xs uppercase tracking-widest text-muted-foreground mb-3">System Resources</h2>

      <div className={cn("grid gap-3", isMobile ? "grid-cols-1" : "grid-cols-2")}>
        <Card>
          <CardContent className="p-4">
            <div className="flex items-center gap-2 mb-2">
              <Cpu className="w-4 h-4 text-muted-foreground" />
              <span className="text-sm font-medium">CPU</span>
              <span className={cn("ml-auto text-2xl font-bold", usageColor(metrics.system_cpu_pct))}>
                {metrics.system_cpu_pct.toFixed(1)}%
              </span>
            </div>
            <ProgressBar pct={metrics.system_cpu_pct} />
          </CardContent>
        </Card>

        <Card>
          <CardContent className="p-4">
            <div className="flex items-center gap-2 mb-2">
              <MemoryStick className="w-4 h-4 text-muted-foreground" />
              <span className="text-sm font-medium">Memory</span>
              <span className={cn("ml-auto text-2xl font-bold", usageColor(metrics.system_memory_pct))}>
                {metrics.system_memory_pct.toFixed(1)}%
              </span>
            </div>
            <ProgressBar pct={metrics.system_memory_pct} />
            <p className="text-xs text-muted-foreground mt-1">
              {(metrics.system_memory_used_mb / 1024).toFixed(1)} / {(metrics.system_memory_total_mb / 1024).toFixed(1)} GB
            </p>
          </CardContent>
        </Card>
      </div>

      {metrics.agents.length > 0 && (
        <div className="mt-3">
          <h3 className="text-xs uppercase tracking-widest text-muted-foreground mb-2">Agent Resources</h3>
          <div className="space-y-2">
            {metrics.agents.map((agent) => (
              <Card key={agent.agent_id}>
                <CardContent className="p-3">
                  <div className="flex items-center justify-between mb-1">
                    <span className="text-sm font-bold">{agent.agent_id}</span>
                    <div className="flex gap-4 text-xs">
                      <span className={usageColor(agent.cpu_pct)}>CPU {agent.cpu_pct.toFixed(1)}%</span>
                      <span className="text-muted-foreground">{agent.memory_mb} MB</span>
                    </div>
                  </div>
                  <ProgressBar pct={agent.cpu_pct} className="h-2" />
                </CardContent>
              </Card>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
