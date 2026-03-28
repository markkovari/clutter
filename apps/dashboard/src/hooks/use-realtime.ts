import { useState, useCallback, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useWebSocket } from "./use-websocket";
import { api } from "@/api/client";
import type {
  ConversationTurn,
  AgentStatusEvent,
  ResourceMetricsEvent,
  PipelineEvent,
  WsEvent,
} from "@clutter/types";

const MAX_CONV_TURNS = 200;

interface RealtimeCallbacks {
  onTaskUpdate?: (taskId: string, status: string, prUrl: string | null, branchName: string | null) => void;
  onTaskDeleted?: (taskId: string) => void;
  onPipelineEvent?: (event: PipelineEvent) => void;
}

export function useRealtime(callbacks?: RealtimeCallbacks) {
  const qc = useQueryClient();
  const [convByTask, setConvByTask] = useState<Map<string, ConversationTurn[]>>(new Map());
  const [convByAgent, setConvByAgent] = useState<Map<string, ConversationTurn[]>>(new Map());
  const [logsByTask, setLogsByTask] = useState<Map<string, string[]>>(new Map());
  const [agentStatuses, setAgentStatuses] = useState<Map<string, AgentStatusEvent>>(new Map());
  const [pipelineByAgent, setPipelineByAgent] = useState<Map<string, PipelineEvent[]>>(new Map());
  const [resourceMetrics, setResourceMetrics] = useState<ResourceMetricsEvent | null>(null);

  const callbacksRef = useRef(callbacks);
  callbacksRef.current = callbacks;

  const handleEvent = useCallback(
    (event: WsEvent) => {
      switch (event.type) {
        case "conversation_turn": {
          setConvByAgent((prev) => {
            const next = new Map(prev);
            next.set(event.agent_id, [...(next.get(event.agent_id) ?? []), event].slice(-MAX_CONV_TURNS));
            return next;
          });
          setConvByTask((prev) => {
            const next = new Map(prev);
            next.set(event.task_id, [...(next.get(event.task_id) ?? []), event].slice(-MAX_CONV_TURNS));
            return next;
          });
          break;
        }
        case "task_update": {
          qc.invalidateQueries({ queryKey: ["tasks"] });
          if (event.status === "deleted") {
            callbacksRef.current?.onTaskDeleted?.(event.task_id);
          } else {
            callbacksRef.current?.onTaskUpdate?.(event.task_id, event.status, event.pr_url, event.branch_name);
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
          setPipelineByAgent((prev) => {
            const next = new Map(prev);
            const existing = next.get(event.agent_id) ?? [];
            // Replace if same stage, otherwise append
            const idx = existing.findIndex((e) => e.stage === event.stage);
            if (idx >= 0) {
              const updated = [...existing];
              updated[idx] = event;
              next.set(event.agent_id, updated);
            } else {
              next.set(event.agent_id, [...existing, event]);
            }
            return next;
          });
          callbacksRef.current?.onPipelineEvent?.(event);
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
    },
    [qc],
  );

  const wsStatus = useWebSocket(handleEvent);

  const clearAgentConversation = useCallback((agentId: string) => {
    setConvByAgent((p) => {
      const n = new Map(p);
      n.delete(agentId);
      return n;
    });
  }, []);

  const killAgent = useCallback(async (agentId: string) => {
    try {
      await api.agents.kill(agentId);
      setAgentStatuses((prev) => {
        const next = new Map(prev);
        const existing = next.get(agentId);
        if (existing) next.set(agentId, { ...existing, status: "killed" });
        return next;
      });
    } catch {
      /* best-effort */
    }
  }, []);

  const agents = Array.from(
    new Set([...Array.from(agentStatuses.keys()), ...Array.from(convByAgent.keys())]),
  ).sort();

  return {
    wsStatus,
    convByTask,
    convByAgent,
    logsByTask,
    agentStatuses,
    pipelineByAgent,
    resourceMetrics,
    agents,
    clearAgentConversation,
    killAgent,
  };
}
