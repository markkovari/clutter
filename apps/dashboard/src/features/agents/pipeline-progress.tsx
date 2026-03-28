import { GitBranch, Brain, Bot, GitCommit, GitPullRequest, Loader2, Check, X } from "lucide-react";
import { cn } from "@clutter/ui";
import type { PipelineEvent } from "@clutter/types";

const PIPELINE_STEPS: { key: string; label: string; icon: typeof GitBranch; altKeys: string[] }[] = [
  { key: "clone", label: "Clone", icon: GitBranch, altKeys: [] },
  { key: "knowledge", label: "Knowledge", icon: Brain, altKeys: ["knowledge.query"] },
  { key: "claude", label: "Claude", icon: Bot, altKeys: ["claude.implement"] },
  { key: "git", label: "Commit", icon: GitCommit, altKeys: ["git.commit", "git.push"] },
  { key: "gh", label: "PR", icon: GitPullRequest, altKeys: ["gh.pr"] },
];

function getStepStatus(
  stepKey: string,
  altKeys: readonly string[] | undefined,
  events: PipelineEvent[],
): "idle" | "running" | "success" | "failed" {
  const keys = [stepKey, ...(altKeys ?? [])];
  const matching = events.filter((e) => keys.some((k) => e.stage.startsWith(k)));
  if (matching.length === 0) return "idle";

  // Use the latest event for this step
  const latest = matching[matching.length - 1];
  if (latest.status === "started") return "running";
  if (latest.status === "success") return "success";
  if (latest.status === "failed") return "failed";
  return "idle";
}

interface PipelineProgressProps {
  events: PipelineEvent[];
}

export function PipelineProgress({ events }: PipelineProgressProps) {
  if (events.length === 0) return null;

  return (
    <div className="flex items-center gap-0.5 mt-2">
      {PIPELINE_STEPS.map((step, i) => {
        const status = getStepStatus(step.key, step.altKeys, events);
        const Icon = step.icon;

        return (
          <div key={step.key} className="flex items-center">
            <div
              className={cn(
                "flex items-center gap-1 px-1.5 py-0.5 rounded text-[10px] font-medium transition-colors",
                status === "success" && "bg-green-950/60 text-success",
                status === "failed" && "bg-red-950/60 text-destructive",
                status === "running" && "bg-blue-950/60 text-primary",
                status === "idle" && "text-muted-foreground/50",
              )}
              title={`${step.label}: ${status}`}
            >
              {status === "running" ? (
                <Loader2 className="w-3 h-3 animate-spin" />
              ) : status === "success" ? (
                <Check className="w-3 h-3" />
              ) : status === "failed" ? (
                <X className="w-3 h-3" />
              ) : (
                <Icon className="w-3 h-3" />
              )}
              <span className="hidden md:inline">{step.label}</span>
            </div>
            {i < PIPELINE_STEPS.length - 1 && (
              <div
                className={cn(
                  "w-2 h-px mx-0.5",
                  status === "success" ? "bg-success/50" : "bg-border",
                )}
              />
            )}
          </div>
        );
      })}
    </div>
  );
}
