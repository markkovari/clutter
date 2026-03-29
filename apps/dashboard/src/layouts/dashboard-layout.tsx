import { useState, useCallback } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { Task, PipelineEvent } from "@clutter/types";

import { useIsMobile } from "@/hooks/use-mobile";
import { useRealtime } from "@/hooks/use-realtime";
import { useFailures } from "@/hooks/use-tasks";
import { api } from "@/api/client";

import { DashboardHeader } from "./dashboard-header";
import { MobileNav, type MobileView } from "./mobile-nav";
import { SidebarNav, type DesktopView } from "./sidebar-nav";

import { ProjectSwitcher } from "@/features/projects/project-switcher";
import { ProjectTasks } from "@/features/projects/project-tasks";
import { TaskDetail } from "@/features/tasks/task-detail";
import { AgentPanel } from "@/features/agents/agent-panel";
import { KnowledgePage } from "@/features/knowledge/knowledge-page";
import { ResourceMonitor } from "@/features/resources/resource-monitor";
import { ClusterPanel } from "@/features/cluster/cluster-panel";
import { FailureList } from "@/features/failures/failure-list";
import { AlertsPanel } from "@/features/alerts/alerts-panel";
import { FailureStages } from "@/features/stats/failure-stages";
import { CostPanel } from "@/features/costs/cost-panel";
import { useAlerts, useStats } from "@/hooks/use-stats";

export function DashboardLayout() {
  const isMobile = useIsMobile();
  const qc = useQueryClient();
  const [mobileView, setMobileView] = useState<MobileView>("tasks");
  const [desktopView, setDesktopView] = useState<DesktopView>("project");
  const [showNewProject, setShowNewProject] = useState(false);

  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(null);
  const [selectedTask, setSelectedTask] = useState<Task | null>(null);
  const [taskEvents, setTaskEvents] = useState<PipelineEvent[]>([]);
  const [selectedAgent, setSelectedAgent] = useState<string | null>(null);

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
  const { alerts } = useAlerts();
  const { stats } = useStats();

  const openTask = useCallback(async (task: Task) => {
    setSelectedTask(task);
    if (task.id) {
      try { setTaskEvents(await api.tasks.events(task.id)); } catch { setTaskEvents([]); }
    }
  }, []);

  const handleKillAgent = useCallback(
    async (agentId: string) => {
      if (!confirm(`Kill agent ${agentId}?`)) return;
      await realtime.killAgent(agentId);
    },
    [realtime],
  );

  const taskConvTurns = selectedTask?.id ? (realtime.convByTask.get(selectedTask.id) ?? []) : [];
  const taskLogs = selectedTask?.id ? (realtime.logsByTask.get(selectedTask.id) ?? []) : [];

  const taskDetail = selectedTask && (
    <TaskDetail
      task={selectedTask}
      events={taskEvents}
      convTurns={taskConvTurns}
      logs={taskLogs}
      isMobile={isMobile}
      onClose={() => { setSelectedTask(null); setTaskEvents([]); }}
      onUpdated={() => {
        qc.invalidateQueries({ queryKey: ["tasks"] });
        qc.invalidateQueries({ queryKey: ["project-tasks"] });
        qc.invalidateQueries({ queryKey: ["project-stats"] });
        if (selectedTask.id) api.tasks.events(selectedTask.id).then(setTaskEvents).catch(() => {});
      }}
      onDeleted={() => {
        setSelectedTask(null);
        setTaskEvents([]);
        qc.invalidateQueries({ queryKey: ["tasks"] });
        qc.invalidateQueries({ queryKey: ["project-tasks"] });
        qc.invalidateQueries({ queryKey: ["project-stats"] });
      }}
    />
  );

  // ── Mobile ─────────────────────────────────────────────────────────────
  if (isMobile) {
    return (
      <div className="min-h-dvh p-3 pb-20">
        <DashboardHeader wsStatus={realtime.wsStatus} isLoading={false} isMobile onRefresh={() => qc.invalidateQueries()} />
        <ProjectSwitcher selectedProjectId={selectedProjectId} onSelectProject={setSelectedProjectId} />
        <MobileNav activeView={mobileView} agentCount={realtime.agents.length} failureCount={failures.length} alertCount={alerts.length} onChangeView={setMobileView} />

        {mobileView === "tasks" && selectedProjectId && (
          <ProjectTasks projectId={selectedProjectId} selectedTaskId={selectedTask?.id ?? null} onOpenTask={openTask} />
        )}
        {mobileView === "tasks" && !selectedProjectId && (
          <p className="text-muted-foreground text-sm text-center py-8">Select a project above to view tasks.</p>
        )}
        {mobileView === "agents" && (
          <AgentPanel agents={realtime.agents} agentStatuses={realtime.agentStatuses} convByAgent={realtime.convByAgent}
            pipelineByAgent={realtime.pipelineByAgent}
            selectedAgent={selectedAgent} showConversation={!selectedTask} isMobile
            onSelectAgent={setSelectedAgent} onKillAgent={handleKillAgent} onClearConversation={realtime.clearAgentConversation} />
        )}
        {mobileView === "knowledge" && <KnowledgePage />}
        {mobileView === "alerts" && <AlertsPanel />}
        {mobileView === "costs" && <CostPanel />}
        {mobileView === "system" && (
          <>
            <ClusterPanel />
            <div className="mt-4"><ResourceMonitor metrics={realtime.resourceMetrics} isMobile /></div>
            {stats && <div className="mt-4"><FailureStages stats={stats} /></div>}
          </>
        )}
        {mobileView === "failures" && <FailureList failures={failures} />}
        {taskDetail}
      </div>
    );
  }

  // ── Desktop — sidebar + main content ───────────────────────────────────
  return (
    <div className="min-h-dvh flex flex-col">
      <div className="px-6 pt-4 pb-2">
        <DashboardHeader wsStatus={realtime.wsStatus} isLoading={false} isMobile={false} onRefresh={() => qc.invalidateQueries()} />
      </div>

      <div className="flex flex-1 min-h-0">
        <SidebarNav
          activeView={desktopView}
          selectedProjectId={selectedProjectId}
          agentCount={realtime.agents.length}
          failureCount={failures.length}
          alertCount={alerts.length}
          onChangeView={setDesktopView}
          onSelectProject={(id) => { setSelectedProjectId(id); setDesktopView("project"); }}
          onNewProject={() => setShowNewProject(true)}
        />

        <div className="flex-1 overflow-y-auto p-6">
          {desktopView === "project" && selectedProjectId && (
            <ProjectTasks projectId={selectedProjectId} selectedTaskId={selectedTask?.id ?? null} onOpenTask={openTask} />
          )}
          {desktopView === "project" && !selectedProjectId && (
            showNewProject ? (
              <ProjectSwitcher selectedProjectId={selectedProjectId} onSelectProject={(id) => { setSelectedProjectId(id); setShowNewProject(false); }} />
            ) : (
              <div className="text-center py-16">
                <p className="text-muted-foreground text-lg mb-2">Select a project from the sidebar</p>
                <p className="text-muted-foreground text-sm">or create a new one to get started</p>
              </div>
            )
          )}
          {desktopView === "agents" && (
            <AgentPanel agents={realtime.agents} agentStatuses={realtime.agentStatuses} convByAgent={realtime.convByAgent}
              pipelineByAgent={realtime.pipelineByAgent}
              selectedAgent={selectedAgent} showConversation={!selectedTask} isMobile={false}
              onSelectAgent={(id) => setSelectedAgent(id ?? (selectedAgent === id ? null : id))}
              onKillAgent={handleKillAgent} onClearConversation={realtime.clearAgentConversation} />
          )}
          {desktopView === "knowledge" && <KnowledgePage />}
          {desktopView === "alerts" && <AlertsPanel />}
          {desktopView === "costs" && <CostPanel />}
          {desktopView === "system" && (
            <>
              <ClusterPanel />
              <div className="mt-6"><ResourceMonitor metrics={realtime.resourceMetrics} isMobile={false} /></div>
              {stats && <div className="mt-6"><FailureStages stats={stats} /></div>}
            </>
          )}
          {desktopView === "failures" && <FailureList failures={failures} />}
        </div>
      </div>

      {taskDetail}
    </div>
  );
}
