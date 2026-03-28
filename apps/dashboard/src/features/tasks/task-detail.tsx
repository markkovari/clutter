import { useEffect, useRef, useState } from "react";
import { X, RotateCcw, Pencil, Trash2, MessageSquare, Activity, Terminal, Loader2 } from "lucide-react";
import { Button, Input, StatusBadge, cn } from "@clutter/ui";
import { api } from "@/api/client";
import type { Task, PipelineEvent, ConversationTurn } from "@clutter/types";

interface TaskDetailProps {
  task: Task;
  events: PipelineEvent[];
  convTurns: ConversationTurn[];
  logs: string[];
  isMobile: boolean;
  onClose: () => void;
  onUpdated: () => void;
  onDeleted: () => void;
}

type Tab = "conversation" | "events" | "logs";

export function TaskDetail({
  task,
  events,
  convTurns,
  logs,
  isMobile,
  onClose,
  onUpdated,
  onDeleted,
}: TaskDetailProps) {
  const convEndRef = useRef<HTMLDivElement | null>(null);
  const [editing, setEditing] = useState(false);
  const [editDesc, setEditDesc] = useState(task.description);
  const [editRepo, setEditRepo] = useState(task.repo_url ?? "");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const [activeTab, setActiveTab] = useState<Tab>("conversation");

  useEffect(() => {
    convEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [convTurns]);

  useEffect(() => {
    setEditDesc(task.description);
    setEditRepo(task.repo_url ?? "");
  }, [task.description, task.repo_url]);

  const isStreaming = task.status === "claimed" || task.status === "in_progress";
  const canEdit = task.status === "open" || task.status === "failed" || task.status === "done";
  const canRequeue = task.status === "failed" || task.status === "done";
  const canDelete = task.status !== "in_progress" && task.status !== "claimed";

  async function saveEdit() {
    if (!task.id) return;
    setBusy(true);
    setErr("");
    try {
      const body: Record<string, unknown> = {};
      if (editDesc.trim() !== task.description) body.description = editDesc.trim();
      const repoVal = editRepo.trim();
      if (repoVal !== (task.repo_url ?? "")) body.repo_url = repoVal === "" ? null : repoVal;
      if (Object.keys(body).length === 0) {
        setEditing(false);
        return;
      }
      const res = await api.tasks.update(task.id, body as { description?: string; repo_url?: string | null });
      if (!res.ok) throw new Error(await res.text());
      setEditing(false);
      onUpdated();
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleRequeue() {
    if (!task.id) return;
    setBusy(true);
    setErr("");
    try {
      const res = await api.tasks.requeue(task.id);
      if (!res.ok) throw new Error(await res.text());
      onUpdated();
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleDelete() {
    if (!task.id || !confirm("Delete this task?")) return;
    setBusy(true);
    setErr("");
    try {
      const res = await api.tasks.delete(task.id);
      if (!res.ok && res.status !== 204) throw new Error(await res.text());
      onDeleted();
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  }

  const tabs: { key: Tab; label: string; icon: React.ReactNode; count: number }[] = [
    { key: "conversation", label: "Chat", icon: <MessageSquare className="w-4 h-4" />, count: convTurns.length },
    { key: "events", label: "Events", icon: <Activity className="w-4 h-4" />, count: events.length },
    { key: "logs", label: "Logs", icon: <Terminal className="w-4 h-4" />, count: logs.length },
  ];

  return (
    <div
      className={cn(
        "fixed top-0 right-0 h-dvh bg-background flex flex-col z-50",
        isMobile ? "w-screen" : "w-[520px] border-l",
      )}
    >
      {/* Header */}
      <div className="p-4 border-b sticky top-0 bg-background z-10">
        <div className="flex justify-between items-start gap-3">
          <div className="flex-1 min-w-0">
            {editing ? (
              <div className="flex flex-col gap-3">
                <Input value={editDesc} onChange={(e) => setEditDesc(e.target.value)} placeholder="Description" />
                <Input value={editRepo} onChange={(e) => setEditRepo(e.target.value)} placeholder="Repo URL (leave blank to clear)" />
                <div className="flex gap-2">
                  <Button onClick={saveEdit} disabled={busy} variant="success" size="sm">Save</Button>
                  <Button onClick={() => setEditing(false)} variant="secondary" size="sm">Cancel</Button>
                </div>
                {err && <p className="text-destructive text-sm">{err}</p>}
              </div>
            ) : (
              <>
                <h2 className="text-base md:text-lg font-bold text-foreground break-words">{task.description}</h2>
                <div className="mt-2 flex gap-2 flex-wrap items-center">
                  <StatusBadge status={task.status} />
                  {task.claimed_by && <span className="text-xs text-muted-foreground">by {task.claimed_by}</span>}
                </div>
                {task.repo_url && (
                  <a href={task.repo_url} target="_blank" rel="noreferrer" className="text-xs text-primary block mt-1 break-all hover:underline">
                    {task.repo_url.replace("https://github.com/", "")}
                  </a>
                )}
                {(task.branch_name || task.pr_url) && (
                  <div className="mt-1 flex gap-3 flex-wrap">
                    {task.branch_name && <span className="text-xs text-primary">branch: {task.branch_name}</span>}
                    {task.pr_url && (
                      <a href={task.pr_url} target="_blank" rel="noreferrer" className="text-xs text-success hover:underline">
                        PR link
                      </a>
                    )}
                  </div>
                )}
                <div className="mt-3 flex gap-2 flex-wrap">
                  {canEdit && (
                    <Button onClick={() => setEditing(true)} variant="secondary" size="sm">
                      <Pencil className="w-3 h-3 mr-1" />Edit
                    </Button>
                  )}
                  {canRequeue && (
                    <Button onClick={handleRequeue} disabled={busy} variant="secondary" size="sm">
                      <RotateCcw className="w-3 h-3 mr-1" />Requeue
                    </Button>
                  )}
                  {canDelete && (
                    <Button onClick={handleDelete} disabled={busy} variant="destructive" size="sm">
                      <Trash2 className="w-3 h-3 mr-1" />Delete
                    </Button>
                  )}
                </div>
                {err && <p className="text-destructive text-sm mt-2">{err}</p>}
              </>
            )}
          </div>
          <Button onClick={onClose} variant="ghost" size="icon" className="shrink-0">
            <X className="w-5 h-5" />
          </Button>
        </div>
      </div>

      {/* Tab bar */}
      <div className="flex border-b">
        {tabs.map((tab) => (
          <button
            key={tab.key}
            onClick={() => setActiveTab(tab.key)}
            className={cn(
              "flex-1 flex items-center justify-center gap-1.5 py-3 text-sm font-medium min-h-[44px] transition-colors cursor-pointer",
              activeTab === tab.key ? "text-foreground border-b-2 border-primary" : "text-muted-foreground hover:text-foreground",
            )}
          >
            {tab.icon}
            {tab.label}
            <span className="text-xs text-muted-foreground">({tab.count})</span>
          </button>
        ))}
      </div>

      {/* Tab content */}
      <div className="flex-1 overflow-y-auto p-4">
        {activeTab === "logs" && (
          <>
            {isStreaming && (
              <div className="flex items-center gap-2 mb-3 text-xs text-primary">
                <Loader2 className="w-3 h-3 animate-spin" />
                <span>Streaming agent logs</span>
              </div>
            )}
            {logs.length === 0 ? (
              <p className="text-sm text-muted-foreground">
                {isStreaming ? "Waiting for log output..." : "No system logs yet."}
              </p>
            ) : (
              <div className="bg-[#010409] border rounded-lg p-3 text-xs font-mono space-y-px">
                {logs.map((line, i) => (
                  <div
                    key={i}
                    className={cn(
                      "whitespace-pre-wrap break-all",
                      (line.includes("FATAL") || line.includes("ERROR"))
                        ? "text-destructive"
                        : line.includes("WARN")
                          ? "text-warning"
                          : line.includes("Step:")
                            ? "text-success"
                            : "text-primary",
                    )}
                  >
                    {line}
                  </div>
                ))}
                {isStreaming && (
                  <div className="text-muted-foreground animate-pulse">▌</div>
                )}
              </div>
            )}
          </>
        )}

        {activeTab === "events" &&
          (events.length === 0 ? (
            <p className="text-sm text-muted-foreground">No events recorded yet.</p>
          ) : (
            <div className="space-y-2">
              {events.map((ev, i) => (
                <div key={i} className="flex items-baseline gap-2 text-sm flex-wrap">
                  <span className="text-muted-foreground text-xs shrink-0">
                    {new Date(ev.timestamp).toLocaleTimeString()}
                  </span>
                  <StatusBadge status={ev.status} />
                  <span>{ev.stage}</span>
                  {ev.error && <span className="text-destructive w-full break-words text-xs mt-0.5">{ev.error}</span>}
                </div>
              ))}
            </div>
          ))}

        {activeTab === "conversation" && (
          <>
            {isStreaming && (
              <div className="flex items-center gap-2 mb-3 text-xs text-primary">
                <Loader2 className="w-3 h-3 animate-spin" />
                <span>Agent is working — conversation streams in real-time</span>
              </div>
            )}
            {convTurns.length === 0 ? (
              <p className="text-sm text-muted-foreground">
                {isStreaming ? "Waiting for first message..." : "No conversation turns yet."}
              </p>
            ) : (
              <div className="space-y-3">
                {convTurns.map((turn, i) => (
                  <div key={i} className={cn("flex flex-col", turn.role === "user" ? "items-end" : "items-start")}>
                    <span className="text-xs text-muted-foreground mb-0.5">
                      {turn.role} · {new Date(turn.timestamp).toLocaleTimeString()}
                    </span>
                    <div
                      className={cn(
                        "border rounded-lg px-3 py-2 max-w-[95%] text-sm whitespace-pre-wrap break-words leading-relaxed",
                        turn.role === "user" ? "bg-blue-950/40" : turn.role === "assistant" ? "bg-accent" : "bg-muted",
                      )}
                    >
                      {turn.content}
                    </div>
                  </div>
                ))}
                {isStreaming && (
                  <div className="flex items-start">
                    <div className="border rounded-lg px-3 py-2 bg-accent text-sm">
                      <Loader2 className="w-4 h-4 animate-spin text-muted-foreground" />
                    </div>
                  </div>
                )}
                <div ref={convEndRef} />
              </div>
            )}
          </>
        )}
      </div>
    </div>
  );
}
