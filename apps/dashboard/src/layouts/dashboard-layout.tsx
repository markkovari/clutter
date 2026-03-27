import { useState, useCallback } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { cn } from "@clutter/ui";
import type { Task, PipelineEvent } from "@clutter/types";

import { useIsMobile } from "@/hooks/use-mobile";
import { useRealtime } from "@/hooks/use-realtime";
import { useTasks, useAddTask, useFailures } from "@/hooks/use-tasks";
import { useCollapsibleGroups } from "@/hooks/use-projects";
import { api } from "@/api/client";

import { DashboardHeader } from "./dashboard-header";
import { MobileNav, type MobileView } from "./mobile-nav";

import { SummaryCards } from "@/features/tasks/summary-cards";
import { TaskList } from "@/features/tasks/task-list";
import { TaskDetail } from "@/features/tasks/task-detail";
import { AgentPanel } from "@/features/agents/agent-panel";
import { ProjectPanel } from "@/features/projects/project-panel";
import { KnowledgeSearch } from "@/features/knowledge/knowledge-search";
import { ResourceMonitor } from "@/features/resources/resource-monitor";
import { FailureList } from "@/features/failures/failure-list";

export function DashboardLayout() {
  const isMobile = useIsMobile();
  const qc = useQueryClient();
  const [mobileView, setMobileView] = useState<MobileView>("projects");

  // ── Task selection state ──────────────────────────────────────────────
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

  // ── Server state ──────────────────────────────────────────────────────
  const { tasks, isLoading, counts } = useTasks();
  const failures = useFailures();
  const { collapsed: taskCollapsed, toggle: toggleTaskGroup } = useCollapsibleGroups();

  const addTask = useAddTask();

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

  const handleAddTask = useCallback(
    (description: string, repoUrl?: string) => {
      addTask.mutate({ description, repoUrl });
    },
    [addTask],
  );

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
        isLoading={isLoading}
        isMobile={isMobile}
        onRefresh={() => qc.invalidateQueries()}
      />

      <SummaryCards counts={counts} />

      {!isMobile && (
        <div className="mb-8">
          <ResourceMonitor metrics={realtime.resourceMetrics} isMobile={isMobile} />
        </div>
      )}

      {isMobile ? (
        <>
          <MobileNav
            activeView={mobileView}
            taskCount={tasks.length}
            agentCount={realtime.agents.length}
            failureCount={failures.length}
            onChangeView={setMobileView}
          />

          {mobileView === "projects" && (
            <ProjectPanel onOpenTask={openTask} selectedTaskId={selectedTask?.id ?? null} />
          )}
          {mobileView === "tasks" && (
            <TaskList
              tasks={tasks}
              selectedTaskId={selectedTask?.id ?? null}
              collapsedGroups={taskCollapsed}
              onToggleGroup={toggleTaskGroup}
              onSelectTask={openTask}
              onAddTask={handleAddTask}
              addTaskPending={addTask.isPending}
              addTaskError={addTask.isError ? String(addTask.error) : null}
            />
          )}
          {mobileView === "agents" && (
            <AgentPanel
              agents={realtime.agents}
              agentStatuses={realtime.agentStatuses}
              convByAgent={realtime.convByAgent}
              selectedAgent={selectedAgent}
              showConversation={!selectedTask}
              isMobile={isMobile}
              onSelectAgent={setSelectedAgent}
              onKillAgent={handleKillAgent}
              onClearConversation={realtime.clearAgentConversation}
            />
          )}
          {mobileView === "system" && (
            <ResourceMonitor metrics={realtime.resourceMetrics} isMobile={isMobile} />
          )}
          {mobileView === "failures" && <FailureList failures={failures} />}
        </>
      ) : (
        <>
          <div className="grid grid-cols-3 gap-6 mb-8">
            <ProjectPanel onOpenTask={openTask} selectedTaskId={selectedTask?.id ?? null} />
            <TaskList
              tasks={tasks}
              selectedTaskId={selectedTask?.id ?? null}
              collapsedGroups={taskCollapsed}
              onToggleGroup={toggleTaskGroup}
              onSelectTask={openTask}
              onAddTask={handleAddTask}
              addTaskPending={addTask.isPending}
              addTaskError={addTask.isError ? String(addTask.error) : null}
            />
            <AgentPanel
              agents={realtime.agents}
              agentStatuses={realtime.agentStatuses}
              convByAgent={realtime.convByAgent}
              selectedAgent={selectedAgent}
              showConversation={!selectedTask}
              isMobile={isMobile}
              onSelectAgent={(id) => setSelectedAgent(id ?? (selectedAgent === id ? null : id))}
              onKillAgent={handleKillAgent}
              onClearConversation={realtime.clearAgentConversation}
            />
          </div>

          <div className="grid grid-cols-2 gap-6 mb-8">
            <KnowledgeSearch />
            {failures.length > 0 ? <FailureList failures={failures} /> : <div />}
          </div>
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
            if (selectedTask.id)
              api.tasks.events(selectedTask.id).then(setTaskEvents).catch(() => {});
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
