import { useEffect, useRef, useState, useCallback } from "react";
import { useQuery, useMutation, useQueryClient, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { Plus, RefreshCw, Skull, ExternalLink } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Card, CardContent } from "@/components/ui/card";
import { StatusBadge } from "@/components/ui/badge";
import { TaskDetail } from "@/components/task-detail";
import { KnowledgeSearch } from "@/components/knowledge-search";
import { ResourceMonitorPanel } from "@/components/resource-monitor";
import { ProjectPanel } from "@/components/project-panel";
import { useWebSocket } from "@/hooks/use-websocket";
import { useIsMobile } from "@/hooks/use-mobile";
import { api } from "@/lib/api";
import { cn } from "@/lib/utils";
import type { Task, PipelineEvent, ConversationTurn, AgentStatusEvent, ResourceMetricsEvent, WsEvent } from "@/lib/types";

const MAX_CONV_TURNS = 200;

type MobileView = "projects" | "tasks" | "agents" | "system" | "failures";

const queryClient = new QueryClient({
  defaultOptions: { queries: { refetchInterval: 15_000, retry: 1 } },
});

function Dashboard() {
  const isMobile = useIsMobile();
  const qc = useQueryClient();
  const [mobileView, setMobileView] = useState<MobileView>("projects");
  const [resourceMetrics, setResourceMetrics] = useState<ResourceMetricsEvent | null>(null);

  // ── Server state via React Query ────────────────────────────────────────
  const { data: tasks = [], isLoading } = useQuery({ queryKey: ["tasks"], queryFn: api.tasks.list });
  const { data: failures = [] } = useQuery({ queryKey: ["failures"], queryFn: api.events.failures });

  // ── Realtime state ──────────────────────────────────────────────────────
  const [convByTask, setConvByTask] = useState<Map<string, ConversationTurn[]>>(new Map());
  const [convByAgent, setConvByAgent] = useState<Map<string, ConversationTurn[]>>(new Map());
  const [logsByTask, setLogsByTask] = useState<Map<string, string[]>>(new Map());
  const [agentStatuses, setAgentStatuses] = useState<Map<string, AgentStatusEvent>>(new Map());
  const [selectedAgent, setSelectedAgent] = useState<string | null>(null);
  const logEndRef = useRef<HTMLDivElement | null>(null);

  const [selectedTask, setSelectedTask] = useState<Task | null>(null);
  const [taskEvents, setTaskEvents] = useState<PipelineEvent[]>([]);

  // ── Add task mutation ───────────────────────────────────────────────────
  const [newDesc, setNewDesc] = useState("");
  const [newRepo, setNewRepo] = useState("");
  const addTask = useMutation({
    mutationFn: () => api.tasks.create(newDesc.trim(), newRepo.trim() || undefined),
    onSuccess: () => {
      setNewDesc("");
      setNewRepo("");
      qc.invalidateQueries({ queryKey: ["tasks"] });
    },
  });

  // ── WebSocket ───────────────────────────────────────────────────────────
  const handleWsEvent = useCallback((event: WsEvent) => {
    switch (event.type) {
      case "conversation_turn": {
        const turn = event;
        setConvByAgent((prev) => {
          const next = new Map(prev);
          next.set(turn.agent_id, [...(next.get(turn.agent_id) ?? []), turn].slice(-MAX_CONV_TURNS));
          return next;
        });
        setConvByTask((prev) => {
          const next = new Map(prev);
          next.set(turn.task_id, [...(next.get(turn.task_id) ?? []), turn].slice(-MAX_CONV_TURNS));
          return next;
        });
        setSelectedAgent((prev) => prev ?? turn.agent_id);
        break;
      }
      case "task_update": {
        qc.invalidateQueries({ queryKey: ["tasks"] });
        if (event.status === "deleted") {
          setSelectedTask((prev) => prev?.id === event.task_id ? null : prev);
        } else {
          setSelectedTask((prev) =>
            prev?.id === event.task_id
              ? { ...prev, status: event.status as Task["status"], pr_url: event.pr_url, branch_name: event.branch_name }
              : prev
          );
        }
        break;
      }
      case "agent_status": {
        setAgentStatuses((prev) => {
          const next = new Map(prev);
          next.set(event.agent_id, event);
          return next;
        });
        break;
      }
      case "pipeline_event": {
        if (event.status === "failed") {
          qc.invalidateQueries({ queryKey: ["failures"] });
        }
        setSelectedTask((prev) => {
          if (prev?.id === event.task_id || prev?.claimed_by === event.agent_id) {
            setTaskEvents((evts) => [...evts, event]);
          }
          return prev;
        });
        break;
      }
      case "system_log": {
        setLogsByTask((prev) => {
          const next = new Map(prev);
          next.set(event.task_id, [...(next.get(event.task_id) ?? []), ...event.lines].slice(-500));
          return next;
        });
        break;
      }
      case "resource_metrics": {
        setResourceMetrics(event);
        break;
      }
    }
  }, [qc]);

  const wsStatus = useWebSocket(handleWsEvent);

  useEffect(() => {
    logEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [convByAgent, selectedAgent]);

  async function openTask(task: Task) {
    setSelectedTask(task);
    if (task.id) {
      try {
        setTaskEvents(await api.tasks.events(task.id));
      } catch {
        setTaskEvents([]);
      }
    }
  }

  async function killAgent(agentId: string) {
    if (!confirm(`Kill agent ${agentId}? This will stop its current work.`)) return;
    try {
      await api.agents.kill(agentId);
      setAgentStatuses((prev) => {
        const next = new Map(prev);
        const existing = next.get(agentId);
        if (existing) next.set(agentId, { ...existing, status: "killed" });
        return next;
      });
    } catch { /* best-effort */ }
  }

  // ── Derived data ────────────────────────────────────────────────────────
  const counts = {
    open: tasks.filter((t) => t.status === "open").length,
    active: tasks.filter((t) => ["claimed", "in_progress"].includes(t.status)).length,
    done: tasks.filter((t) => t.status === "done").length,
    failed: tasks.filter((t) => t.status === "failed").length,
  };

  const agents = Array.from(new Set([
    ...Array.from(agentStatuses.keys()),
    ...Array.from(convByAgent.keys()),
  ])).sort();

  const activeConvAgent = selectedAgent ? (convByAgent.get(selectedAgent) ?? []) : [];
  const taskConvTurns = selectedTask?.id ? (convByTask.get(selectedTask.id) ?? []) : [];
  const taskLogs = selectedTask?.id ? (logsByTask.get(selectedTask.id) ?? []) : [];

  // ── Summary cards ─────────────────────────────────────────────────────────
  const summaryCards = (
    <div className="grid grid-cols-2 md:grid-cols-4 gap-3 md:gap-4 mb-4 md:mb-8">
      {([["Open", counts.open, "open"], ["Active", counts.active, "in_progress"],
        ["Done", counts.done, "done"], ["Failed", counts.failed, "failed"]] as const).map(
        ([label, count, status]) => (
          <Card key={label} className="text-center">
            <CardContent className="p-4 md:p-6">
              <div className={cn("text-3xl md:text-4xl font-bold",
                status === "done" ? "text-success" : status === "failed" ? "text-destructive"
                : status === "in_progress" ? "text-warning" : "text-muted-foreground"
              )}>{count}</div>
              <div className="text-sm text-muted-foreground mt-1">{label}</div>
            </CardContent>
          </Card>
        )
      )}
    </div>
  );

  // ── Task list section ───────────────────────────────────────────────────
  const taskList = (
    <div>
      <h2 className="text-xs uppercase tracking-widest text-muted-foreground mb-3">
        Task Queue ({tasks.length})
      </h2>

      {/* Add task */}
      <form onSubmit={(e) => { e.preventDefault(); if (newDesc.trim()) addTask.mutate(); }} className="space-y-2 mb-4">
        <Input value={newDesc} onChange={(e) => setNewDesc(e.target.value)} placeholder="Task description..." />
        <Input value={newRepo} onChange={(e) => setNewRepo(e.target.value)} placeholder="Repo URL (optional)" />
        <Button type="submit" className="w-full" disabled={addTask.isPending || !newDesc.trim()}>
          <Plus className="w-4 h-4 mr-2" />Add Task
        </Button>
        {addTask.isError && <p className="text-destructive text-sm">{String(addTask.error)}</p>}
      </form>

      {/* Task cards */}
      <div className="space-y-2">
        {tasks.length === 0 ? (
          <p className="text-muted-foreground text-sm">No tasks yet.</p>
        ) : tasks.map((t, i) => (
          <Card
            key={t.id ?? i}
            className={cn("cursor-pointer hover:border-primary/50 transition-colors",
              selectedTask?.id === t.id && "border-primary")}
            onClick={() => openTask(t)}
          >
            <CardContent className="p-3 md:p-4">
              <div className="flex justify-between items-center mb-1">
                <StatusBadge status={t.status} />
                {t.claimed_by && <span className="text-xs text-muted-foreground">{t.claimed_by}</span>}
              </div>
              <p className="text-sm md:text-base font-medium break-words">{t.description}</p>
              {t.repo_url && (
                <a href={t.repo_url} target="_blank" rel="noreferrer"
                  onClick={(e) => e.stopPropagation()}
                  className="text-xs text-primary break-all hover:underline mt-1 inline-flex items-center gap-1">
                  {t.repo_url.replace("https://github.com/", "")}
                  <ExternalLink className="w-3 h-3" />
                </a>
              )}
              {t.pr_url && (
                <a href={t.pr_url} target="_blank" rel="noreferrer"
                  onClick={(e) => e.stopPropagation()}
                  className="text-xs text-success hover:underline block mt-1">
                  PR link
                </a>
              )}
            </CardContent>
          </Card>
        ))}
      </div>
    </div>
  );

  // ── Agent panel ─────────────────────────────────────────────────────────
  const agentPanel = (
    <div>
      <h2 className="text-xs uppercase tracking-widest text-muted-foreground mb-3">
        Agents ({agents.length})
      </h2>
      {agents.length === 0 ? (
        <p className="text-muted-foreground text-sm">No agents active yet.</p>
      ) : (
        <div className="space-y-2">
          {agents.map((agentId) => {
            const st = agentStatuses.get(agentId);
            const turns = convByAgent.get(agentId)?.length ?? 0;
            const isActive = ["running", "in_progress", "claimed"].includes(st?.status ?? "");
            return (
              <Card
                key={agentId}
                className={cn("cursor-pointer hover:border-primary/50 transition-colors",
                  selectedAgent === agentId && "border-primary")}
                onClick={() => setSelectedAgent(selectedAgent === agentId ? null : agentId)}
              >
                <CardContent className="p-3 md:p-4">
                  <div className="flex justify-between items-center gap-2">
                    <span className="font-bold text-sm md:text-base">{agentId}</span>
                    <div className="flex gap-2 items-center">
                      <StatusBadge status={st?.status ?? "idle"} />
                      {isActive && (
                        <Button
                          onClick={(e) => { e.stopPropagation(); killAgent(agentId); }}
                          variant="destructive" size="sm" className="h-7 px-2 text-xs"
                        >
                          <Skull className="w-3 h-3 mr-1" />Kill
                        </Button>
                      )}
                    </div>
                  </div>
                  {st?.current_step && (
                    <p className="text-xs text-muted-foreground mt-1 truncate">{st.current_step}</p>
                  )}
                  <p className="text-xs text-muted-foreground mt-1">
                    {turns} turn{turns !== 1 ? "s" : ""}{st?.iteration ? ` · iteration ${st.iteration}` : ""}
                  </p>
                </CardContent>
              </Card>
            );
          })}
        </div>
      )}

      {/* Inline conversation */}
      {selectedAgent && !selectedTask && (
        <div className="mt-4">
          <div className="flex justify-between items-center mb-2">
            <h3 className="text-xs uppercase tracking-widest text-muted-foreground">
              Conversation -- {selectedAgent} ({activeConvAgent.length} turns)
            </h3>
            <Button
              variant="secondary" size="sm"
              onClick={() => setConvByAgent((p) => { const n = new Map(p); n.delete(selectedAgent); return n; })}
            >Clear</Button>
          </div>
          <Card>
            <CardContent className={cn("p-4 overflow-y-auto space-y-3", isMobile ? "h-[50vh]" : "h-[400px]")}>
              {activeConvAgent.length === 0 ? (
                <p className="text-sm text-muted-foreground">Turns appear here in real-time.</p>
              ) : activeConvAgent.map((turn, i) => (
                <div key={i} className={cn("flex flex-col", turn.role === "user" ? "items-end" : "items-start")}>
                  <span className="text-xs text-muted-foreground mb-0.5">
                    {turn.role} · {new Date(turn.timestamp).toLocaleTimeString()}
                  </span>
                  <div className={cn(
                    "border rounded-lg px-3 py-2 max-w-[95%] md:max-w-[80%] text-sm whitespace-pre-wrap break-words leading-relaxed",
                    turn.role === "user" ? "bg-blue-950/40" : turn.role === "assistant" ? "bg-accent" : "bg-muted",
                  )}>
                    {turn.content}
                  </div>
                </div>
              ))}
              <div ref={logEndRef} />
            </CardContent>
          </Card>
        </div>
      )}
    </div>
  );

  // ── Failures panel ──────────────────────────────────────────────────────
  const failuresPanel = (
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
                  <span className="text-xs text-muted-foreground">{new Date(ev.timestamp).toLocaleTimeString()}</span>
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

  // ── Mobile tab bar ──────────────────────────────────────────────────────
  const navTab = (label: string, view: MobileView, count?: number) => (
    <button
      key={view}
      onClick={() => setMobileView(view)}
      className={cn(
        "flex-1 py-3 text-xs font-medium min-h-[44px] border-b-2 transition-colors cursor-pointer",
        mobileView === view
          ? "text-foreground border-primary bg-card"
          : "text-muted-foreground border-transparent"
      )}
    >
      {label}{count !== undefined ? ` (${count})` : ""}
    </button>
  );

  // ── Render ──────────────────────────────────────────────────────────────
  return (
    <div className={cn("max-w-7xl mx-auto min-h-dvh", isMobile ? "p-3 pb-20" : "p-6")}>
      {/* Header */}
      <div className={cn("flex justify-between border-b pb-3 mb-4 md:mb-6", isMobile ? "flex-col gap-2" : "items-center")}>
        <h1 className="text-lg md:text-2xl font-bold text-foreground">Clutter Dashboard</h1>
        <div className="flex gap-3 items-center flex-wrap">
          <span className={cn("w-2.5 h-2.5 rounded-full",
            wsStatus === "open" ? "bg-success" : wsStatus === "connecting" ? "bg-warning" : "bg-destructive"
          )} />
          <span className="text-sm text-muted-foreground">
            {wsStatus === "open" ? "live" : wsStatus === "connecting" ? "connecting..." : "disconnected"}
          </span>
          <span className="text-sm text-muted-foreground">
            {isLoading ? "refreshing..." : ""}
          </span>
          <Button variant="secondary" size="sm" onClick={() => qc.invalidateQueries()}>
            <RefreshCw className="w-4 h-4" />
          </Button>
        </div>
      </div>

      {summaryCards}

      {/* System resources — always visible on desktop, tab on mobile */}
      {!isMobile && (
        <div className="mb-8">
          <ResourceMonitorPanel metrics={resourceMetrics} isMobile={isMobile} />
        </div>
      )}

      {/* Mobile: bottom nav + views */}
      {isMobile ? (
        <>
          <div className="fixed bottom-0 left-0 right-0 flex bg-background border-t z-40">
            {navTab("Projects", "projects")}
            {navTab("Tasks", "tasks", tasks.length)}
            {navTab("Agents", "agents", agents.length)}
            {navTab("System", "system")}
            {navTab("Fails", "failures", failures.length)}
          </div>

          {mobileView === "projects" && <ProjectPanel onOpenTask={openTask} selectedTaskId={selectedTask?.id ?? null} />}
          {mobileView === "tasks" && taskList}
          {mobileView === "agents" && agentPanel}
          {mobileView === "system" && <ResourceMonitorPanel metrics={resourceMetrics} isMobile={isMobile} />}
          {mobileView === "failures" && failuresPanel}
        </>
      ) : (
        <>
          {/* Desktop: three columns — projects | tasks | agents */}
          <div className="grid grid-cols-3 gap-6 mb-8">
            <ProjectPanel onOpenTask={openTask} selectedTaskId={selectedTask?.id ?? null} />
            {taskList}
            {agentPanel}
          </div>

          <div className="grid grid-cols-2 gap-6 mb-8">
            <KnowledgeSearch />
            {failures.length > 0 ? failuresPanel : <div />}
          </div>
        </>
      )}

      {/* Task detail panel */}
      {selectedTask && (
        <TaskDetail
          task={selectedTask}
          events={taskEvents}
          convTurns={taskConvTurns}
          logs={taskLogs}
          isMobile={isMobile}
          onClose={() => { setSelectedTask(null); setTaskEvents([]); }}
          onUpdated={() => {
            qc.invalidateQueries({ queryKey: ["tasks"] });
            if (selectedTask.id) api.tasks.events(selectedTask.id).then(setTaskEvents).catch(() => {});
          }}
          onDeleted={() => {
            setSelectedTask(null);
            setTaskEvents([]);
            qc.invalidateQueries({ queryKey: ["tasks"] });
          }}
        />
      )}
    </div>
  );
}

export default function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <Dashboard />
    </QueryClientProvider>
  );
}
