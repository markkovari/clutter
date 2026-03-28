import { AgentCard } from "./agent-card";
import { AgentConversation } from "./agent-conversation";
import type { AgentStatusEvent, ConversationTurn, PipelineEvent } from "@clutter/types";

interface AgentPanelProps {
  agents: string[];
  agentStatuses: Map<string, AgentStatusEvent>;
  convByAgent: Map<string, ConversationTurn[]>;
  pipelineByAgent: Map<string, PipelineEvent[]>;
  selectedAgent: string | null;
  showConversation: boolean;
  isMobile: boolean;
  onSelectAgent: (agentId: string | null) => void;
  onKillAgent: (agentId: string) => void;
  onClearConversation: (agentId: string) => void;
}

export function AgentPanel({
  agents,
  agentStatuses,
  convByAgent,
  pipelineByAgent,
  selectedAgent,
  showConversation,
  isMobile,
  onSelectAgent,
  onKillAgent,
  onClearConversation,
}: AgentPanelProps) {
  const activeConv = selectedAgent ? (convByAgent.get(selectedAgent) ?? []) : [];

  return (
    <div>
      <h2 className="text-xs uppercase tracking-widest text-muted-foreground mb-3">
        Agents ({agents.length})
      </h2>
      {agents.length === 0 ? (
        <p className="text-muted-foreground text-sm">No agents active yet.</p>
      ) : (
        <div className="space-y-2">
          {agents.map((agentId) => (
            <AgentCard
              key={agentId}
              agentId={agentId}
              status={agentStatuses.get(agentId)}
              turnCount={convByAgent.get(agentId)?.length ?? 0}
              pipelineEvents={pipelineByAgent.get(agentId) ?? []}
              selected={selectedAgent === agentId}
              onSelect={() => onSelectAgent(selectedAgent === agentId ? null : agentId)}
              onKill={() => onKillAgent(agentId)}
            />
          ))}
        </div>
      )}

      {selectedAgent && showConversation && (
        <AgentConversation
          agentId={selectedAgent}
          turns={activeConv}
          isMobile={isMobile}
          onClear={() => onClearConversation(selectedAgent)}
        />
      )}
    </div>
  );
}
