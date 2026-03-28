import { useQuery } from "@tanstack/react-query";
import { Server, Cpu, MemoryStick, Bot, Layers } from "lucide-react";
import { Card, CardContent, ProgressBar, Badge, cn } from "@clutter/ui";
import { api } from "@/api/client";
import type { ClusterInfo, ClusterNode } from "@clutter/types";

function usageColor(pct: number): string {
  if (pct >= 90) return "text-destructive";
  if (pct >= 70) return "text-warning";
  return "text-success";
}

function NodeCard({ node }: { node: ClusterNode }) {
  const cpuPct = node.cpu_capacity > 0
    ? ((node.cpu_capacity - node.cpu_allocatable) / node.cpu_capacity) * 100
    : 0;
  const memPct = node.memory_capacity_mb > 0
    ? ((node.memory_capacity_mb - node.memory_allocatable_mb) / node.memory_capacity_mb) * 100
    : 0;

  return (
    <Card>
      <CardContent className="p-3">
        <div className="flex items-center justify-between mb-2">
          <div className="flex items-center gap-2">
            <Server className="w-4 h-4 text-muted-foreground" />
            <span className="font-bold text-sm">{node.name}</span>
          </div>
          <Badge
            variant={node.status === "Ready" ? "done" : "failed"}
            className="text-[10px] px-1.5 py-0"
          >
            {node.status}
          </Badge>
        </div>
        <div className="grid grid-cols-2 gap-3">
          <div>
            <div className="flex items-center justify-between text-xs mb-1">
              <span className="text-muted-foreground">CPU</span>
              <span className={usageColor(cpuPct)}>
                {(node.cpu_allocatable / 1000).toFixed(1)} / {(node.cpu_capacity / 1000).toFixed(1)} cores
              </span>
            </div>
            <ProgressBar pct={cpuPct} className="h-1.5" />
          </div>
          <div>
            <div className="flex items-center justify-between text-xs mb-1">
              <span className="text-muted-foreground">Memory</span>
              <span className={usageColor(memPct)}>
                {(node.memory_allocatable_mb / 1024).toFixed(1)} / {(node.memory_capacity_mb / 1024).toFixed(1)} GB
              </span>
            </div>
            <ProgressBar pct={memPct} className="h-1.5" />
          </div>
        </div>
        {node.roles.length > 0 && (
          <div className="mt-2 flex gap-1">
            {node.roles.map((r) => (
              <Badge key={r} variant="default" className="text-[10px] px-1.5 py-0">{r}</Badge>
            ))}
            <span className="text-[10px] text-muted-foreground ml-auto">{node.version}</span>
          </div>
        )}
      </CardContent>
    </Card>
  );
}

export function ClusterPanel() {
  const { data: cluster, isLoading } = useQuery<ClusterInfo>({
    queryKey: ["cluster"],
    queryFn: api.cluster.info,
    refetchInterval: 15_000,
  });

  if (isLoading || !cluster) {
    return (
      <div>
        <h2 className="text-xs uppercase tracking-widest text-muted-foreground mb-3">Cluster</h2>
        <p className="text-sm text-muted-foreground">Loading cluster info...</p>
      </div>
    );
  }

  const runningAgents = cluster.agents.filter((a) => a.status === "running").length;

  return (
    <div>
      <h2 className="text-xs uppercase tracking-widest text-muted-foreground mb-3">
        Cluster ({cluster.backend})
      </h2>

      {/* Summary cards */}
      <div className="grid grid-cols-2 md:grid-cols-4 gap-3 mb-4">
        <Card className="text-center">
          <CardContent className="p-3">
            <div className="flex items-center justify-center gap-1.5 mb-1">
              <Server className="w-4 h-4 text-muted-foreground" />
              <span className="text-2xl font-bold">
                {cluster.totals.nodes_ready}
                <span className="text-sm text-muted-foreground font-normal">/{cluster.totals.node_count}</span>
              </span>
            </div>
            <div className="text-xs text-muted-foreground">Nodes Ready</div>
          </CardContent>
        </Card>

        <Card className="text-center">
          <CardContent className="p-3">
            <div className="flex items-center justify-center gap-1.5 mb-1">
              <Cpu className="w-4 h-4 text-muted-foreground" />
              <span className="text-2xl font-bold">
                {(cluster.totals.cpu_allocatable / 1000).toFixed(0)}
              </span>
            </div>
            <div className="text-xs text-muted-foreground">CPU Cores Available</div>
          </CardContent>
        </Card>

        <Card className="text-center">
          <CardContent className="p-3">
            <div className="flex items-center justify-center gap-1.5 mb-1">
              <MemoryStick className="w-4 h-4 text-muted-foreground" />
              <span className="text-2xl font-bold">
                {(cluster.totals.memory_allocatable_mb / 1024).toFixed(0)}
              </span>
            </div>
            <div className="text-xs text-muted-foreground">GB Memory Available</div>
          </CardContent>
        </Card>

        <Card className="text-center">
          <CardContent className="p-3">
            <div className="flex items-center justify-center gap-1.5 mb-1">
              <Bot className="w-4 h-4 text-primary" />
              <span className={cn("text-2xl font-bold", cluster.schedulable_slots > 0 ? "text-success" : "text-destructive")}>
                {cluster.schedulable_slots}
              </span>
            </div>
            <div className="text-xs text-muted-foreground">
              Agent Slots ({runningAgents} running)
            </div>
          </CardContent>
        </Card>
      </div>

      {/* Node list */}
      <div className="space-y-2 mb-4">
        {cluster.nodes.map((node) => (
          <NodeCard key={node.name} node={node} />
        ))}
      </div>

      {/* Running agents */}
      {cluster.agents.length > 0 && (
        <div>
          <h3 className="text-xs uppercase tracking-widest text-muted-foreground mb-2">
            Agent Jobs ({cluster.agents.length})
          </h3>
          <div className="space-y-1">
            {cluster.agents.map((agent) => (
              <div key={agent.name} className="flex items-center gap-2 text-sm py-1">
                <Layers className="w-3.5 h-3.5 text-muted-foreground" />
                <span className="font-medium">{agent.agent_id || agent.name}</span>
                <Badge
                  variant={agent.status === "running" ? "in_progress" : agent.status === "succeeded" ? "done" : "default"}
                  className="text-[10px] px-1.5 py-0"
                >
                  {agent.status}
                </Badge>
                {agent.task_id && (
                  <span className="text-xs text-muted-foreground truncate">{agent.task_id}</span>
                )}
                <span className="text-xs text-muted-foreground ml-auto">
                  {agent.namespace}
                </span>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
