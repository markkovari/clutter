import { useState, useCallback } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { cn } from "@clutter/ui";
import type { Task, PipelineEvent } from "@clutter/types";

import { useIsMobile } from "@/hooks/use-mobile";
import { useRealtime } from "@/hooks/use-realtime";
import { useFailures } from "@/hooks/use-tasks";
import { api } from "@/api/client";

import { DashboardHeader } from "./dashboard-header";
import { MobileNav, type MobileView } from "./mobile-nav";

import { ProjectSwitcher } from "@/features/projects/project-switcher";
import { ProjectTasks } from "@/features/projects/project-tasks";
import { TaskDetail } from "@/features/tasks/task-detail";
import { AgentPanel } from "@/features/agents/agent-panel";
import { KnowledgePage } from "@/features/knowledge/knowledge-page";
import { ResourceMonitor } from "@/features/resources/resource-monitor";
import { ClusterPanel } from "@/features/cluster/cluster-panel";
import { FailureList } from "@/features/failures/failure-list";

export function DashboardLayout() {
  const isMobile = useIsMobile();
  const qc = useQueryClient();
  const [mobileView, setMobileView] = useState<MobileView>("tasks");

  // ── Project & task selection ────────────────────────────────────────
  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(null);
  const [selectedTask, setSelectedTask] = useState<Task | null>(null);
  const [taskEvents, setTaskEvents] = useState<PipelineEvent[]>([]);
  const [selectedAgent, setSelectedAgent] = useState<string | null>(null);

  // ── Realtime state (WebSocket-driven) ─────────────────────────────────
  const realtime = useRealtime({
    onTaskUpdate: (taskId, status, prUrl, branchName) => {
      setSelectedTask((prev) =>
        prev?.id === taskId
          ? { ...prev, status: status as Task["status"], pr_url: prUrl, branch_name: branchName }
          : prev,
      );
    },
    onTaskDeleted: (taskId) => {
      setSelectedTask((prev) => (prev?.id === taskId ? null : prev));
    },
    onPipelineEvent: (event) => {
      setSelectedTask((prev) => {
        if (prev?.id === event.task_id || prev?.claimed_by === event.agent_id) {
          setTaskEvents((evts) => [...evts, event]);
        }
        return prev;
      });
    },
  });

  const failures = useFailures();

  // ── Handlers ──────────────────────────────────────────────────────────
  const openTask = useCallback(async (task: Task) => {
    setSelectedTask(task);
    if (task.id) {
      try {
        setTaskEvents(await api.tasks.events(task.id));
      } catch {
        setTaskEvents([]);
      }
    }
  }, []);

  const handleKillAgent = useCallback(
    async (agentId: string) => {
      if (!confirm(`Kill agent ${agentId}? This will stop its current work.`)) return;
      await realtime.killAgent(agentId);
    },
    [realtime],
  );

  // ── Derived data ──────────────────────────────────────────────────────
  const taskConvTurns = selectedTask?.id ? (realtime.convByTask.get(selectedTask.id) ?? []) : [];
  const taskLogs = selectedTask?.id ? (realtime.logsByTask.get(selectedTask.id) ?? []) : [];

  // ── Render ────────────────────────────────────────────────────────────
  return (
    <div className={cn("max-w-7xl mx-auto min-h-dvh", isMobile ? "p-3 pb-20" : "p-6")}>
      <DashboardHeader
        wsStatus={realtime.wsStatus}
        isLoading={false}
        isMobile={isMobile}
        onRefresh={() => qc.invalidateQueries()}
      />

      {/* Project switcher — always visible */}
      <ProjectSwitcher
        selectedProjectId={selectedProjectId}
        onSelectProject={setSelectedProjectId}
      />

      {isMobile ? (
        <>
          <MobileNav
            activeView={mobileView}
            agentCount={realtime.agents.length}
            failureCount={failures.length}
            onChangeView={setMobileView}
          />

          {mobileView === "tasks" && selectedProjectId && (
            <ProjectTasks
              projectId={selectedProjectId}
              selectedTaskId={selectedTask?.id ?? null}
              onOpenTask={openTask}
            />
          )}
          {mobileView === "tasks" && !selectedProjectId && (
            <p className="text-muted-foreground text-sm text-center py-8">Select a project above to view tasks.</p>
          )}
          {mobileView === "agents" && (
            <AgentPanel
              agents={realtime.agents}
              agentStatuses={realtime.agentStatuses}
              convByAgent={realtime.convByAgent}
              pipelineByAgent={realtime.pipelineByAgent}
              selectedAgent={selectedAgent}
              showConversation={!selectedTask}
              isMobile={isMobile}
              onSelectAgent={setSelectedAgent}
              onKillAgent={handleKillAgent}
              onClearConversation={realtime.clearAgentConversation}
            />
          )}
          {mobileView === "knowledge" && <KnowledgePage />}
          {mobileView === "system" && (
            <>
              <ClusterPanel />
              <div className="mt-4">
                <ResourceMonitor metrics={realtime.resourceMetrics} isMobile={isMobile} />
              </div>
            </>
          )}
          {mobileView === "failures" && <FailureList failures={failures} />}
        </>
      ) : (
        <>
          {/* Desktop: two columns — project tasks | agents */}
          {selectedProjectId ? (
            <div className="grid grid-cols-[1fr_340px] gap-6 mb-8">
              <ProjectTasks
                projectId={selectedProjectId}
                selectedTaskId={selectedTask?.id ?? null}
                onOpenTask={openTask}
              />
              <AgentPanel
                agents={realtime.agents}
                agentStatuses={realtime.agentStatuses}
                convByAgent={realtime.convByAgent}
                pipelineByAgent={realtime.pipelineByAgent}
                selectedAgent={selectedAgent}
                showConversation={!selectedTask}
                isMobile={isMobile}
                onSelectAgent={(id) => setSelectedAgent(id ?? (selectedAgent === id ? null : id))}
                onKillAgent={handleKillAgent}
                onClearConversation={realtime.clearAgentConversation}
              />
            </div>
          ) : (
            <div className="text-center py-12">
              <p className="text-muted-foreground text-lg">Select a project above to view its tasks.</p>
            </div>
          )}

          {/* Cluster + resources */}
          <div className="mb-8">
            <ClusterPanel />
          </div>

          <div className="mb-8">
            <ResourceMonitor metrics={realtime.resourceMetrics} isMobile={isMobile} />
          </div>

          <div className="mb-8">
            <KnowledgePage />
          </div>

          {failures.length > 0 && (
            <div className="mb-8">
              <FailureList failures={failures} />
            </div>
          )}
        </>
      )}

      {selectedTask && (
        <TaskDetail
          task={selectedTask}
          events={taskEvents}
          convTurns={taskConvTurns}
          logs={taskLogs}
          isMobile={isMobile}
          onClose={() => {
            setSelectedTask(null);
            setTaskEvents([]);
          }}
          onUpdated={() => {
            qc.invalidateQueries({ queryKey: ["tasks"] });
            qc.invalidateQueries({ queryKey: ["project-tasks"] });
            if (selectedTask.id)
              api.tasks.events(selectedTask.id).then(setTaskEvents).catch(() => {});
          }}
          onDeleted={() => {
            setSelectedTask(null);
            setTaskEvents([]);
            qc.invalidateQueries({ queryKey: ["tasks"] });
            qc.invalidateQueries({ queryKey: ["project-tasks"] });
          }}
        />
      )}
    </div>
  );
}
