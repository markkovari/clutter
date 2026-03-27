import { useEffect, useRef, useState, useCallback } from "react";

// ── Types ─────────────────────────────────────────────────────────────────────

interface Task {
  id: string | null;
  description: string;
  repo_url: string | null;
  status: "open" | "claimed" | "in_progress" | "done" | "failed";
  claimed_by: string | null;
  result: string | null;
  branch_name: string | null;
  pr_url: string | null;
  created_at: string;
  updated_at: string;
}

interface PipelineEvent {
  agent_id: string;
  task_id: string;
  stage: string;
  status: "started" | "success" | "failed" | "waiting";
  error: string | null;
  timestamp: string;
}

interface ConversationTurn {
  agent_id: string;
  task_id: string;
  role: string;
  content: string;
  timestamp: string;
}

interface AgentStatusEvent {
  agent_id: string;
  status: string;
  iteration: number;
  current_step: string | null;
}

interface SystemLogEvent {
  agent_id: string;
  task_id: string;
  lines: string[];
}

// Union of all WsEvent variants (tag discriminated)
type WsEvent =
  | ({ type: "conversation_turn" } & ConversationTurn)
  | ({ type: "pipeline_event" } & PipelineEvent)
  | ({ type: "task_update" } & { task_id: string; status: string; pr_url: string | null; branch_name: string | null })
  | ({ type: "agent_status" } & AgentStatusEvent)
  | ({ type: "system_log" } & SystemLogEvent);

// ── Styles ────────────────────────────────────────────────────────────────────

const s = {
  app: {
    padding: "24px",
    maxWidth: "1600px",
    margin: "0 auto",
    fontFamily: "monospace",
    background: "#0d1117",
    minHeight: "100vh",
    color: "#c9d1d9",
  } as const,
  header: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    marginBottom: "24px",
    borderBottom: "1px solid #30363d",
    paddingBottom: "12px",
  } as const,
  title: { fontSize: "20px", color: "#f0f6fc" } as const,
  section: { marginBottom: "32px" } as const,
  sectionTitle: {
    fontSize: "12px",
    color: "#8b949e",
    textTransform: "uppercase" as const,
    letterSpacing: "0.1em",
    marginBottom: "12px",
  },
  table: { width: "100%", borderCollapse: "collapse" as const },
  th: {
    textAlign: "left" as const,
    padding: "6px 12px",
    borderBottom: "1px solid #21262d",
    color: "#8b949e",
    fontSize: "12px",
  },
  td: {
    padding: "6px 12px",
    borderBottom: "1px solid #161b22",
    fontSize: "13px",
    verticalAlign: "top" as const,
  },
  badge: (status: string) => ({
    display: "inline-block",
    padding: "2px 8px",
    borderRadius: "4px",
    fontSize: "11px",
    fontWeight: "bold",
    background: badgeBg(status),
    color: badgeFg(status),
  }),
  input: {
    background: "#161b22",
    border: "1px solid #30363d",
    color: "#c9d1d9",
    padding: "6px 10px",
    borderRadius: "6px",
    fontSize: "13px",
    width: "340px",
  } as const,
  button: {
    background: "#238636",
    color: "#fff",
    border: "none",
    borderRadius: "6px",
    padding: "7px 14px",
    cursor: "pointer",
    fontSize: "13px",
    marginLeft: "8px",
  } as const,
  refreshBtn: {
    background: "#21262d",
    color: "#c9d1d9",
    border: "1px solid #30363d",
    borderRadius: "6px",
    padding: "5px 12px",
    cursor: "pointer",
    fontSize: "12px",
  } as const,
  error: {
    color: "#f85149",
    fontSize: "13px",
    marginBottom: "8px",
  } as const,
};

function badgeBg(status: string): string {
  switch (status) {
    case "open": return "#1c2128";
    case "claimed": return "#1a3a5c";
    case "in_progress": return "#3b2a1a";
    case "done": return "#1a3a2a";
    case "failed": return "#3a1a1a";
    case "success": return "#1a3a2a";
    case "started": return "#1a3a5c";
    case "waiting": return "#3b2a1a";
    case "idle": return "#21262d";
    default: return "#21262d";
  }
}

function badgeFg(status: string): string {
  switch (status) {
    case "done": case "success": return "#3fb950";
    case "failed": return "#f85149";
    case "in_progress": case "started": return "#d29922";
    case "claimed": case "waiting": return "#58a6ff";
    default: return "#8b949e";
  }
}

// ── WebSocket hook ─────────────────────────────────────────────────────────────

function useWebSocket(onEvent: (e: WsEvent) => void) {
  const wsRef = useRef<WebSocket | null>(null);
  const [wsStatus, setWsStatus] = useState<"connecting" | "open" | "closed">("connecting");
  const reconnectTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const connect = useCallback(() => {
    const proto = location.protocol === "https:" ? "wss" : "ws";
    const ws = new WebSocket(`${proto}://${location.host}/ws`);
    wsRef.current = ws;
    setWsStatus("connecting");

    ws.onopen = () => setWsStatus("open");
    ws.onmessage = (ev) => {
      try {
        const data = JSON.parse(ev.data) as WsEvent;
        onEvent(data);
      } catch {
        // ignore malformed frames
      }
    };
    ws.onclose = () => {
      setWsStatus("closed");
      reconnectTimer.current = setTimeout(connect, 3000);
    };
    ws.onerror = () => ws.close();
  }, [onEvent]);

  useEffect(() => {
    connect();
    return () => {
      if (reconnectTimer.current) clearTimeout(reconnectTimer.current);
      wsRef.current?.close();
    };
  }, [connect]);

  return wsStatus;
}

// ── Task Detail Panel ──────────────────────────────────────────────────────────

interface TaskDetailProps {
  task: Task;
  events: PipelineEvent[];
  convTurns: ConversationTurn[];
  logs: string[];
  onClose: () => void;
  onUpdated: () => void;
  onDeleted: () => void;
}

function TaskDetail({ task, events, convTurns, logs, onClose, onUpdated, onDeleted }: TaskDetailProps) {
  const convEndRef = useRef<HTMLDivElement | null>(null);
  const [editing, setEditing] = useState(false);
  const [editDesc, setEditDesc] = useState(task.description);
  const [editRepo, setEditRepo] = useState(task.repo_url ?? "");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");

  useEffect(() => {
    convEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [convTurns]);

  // Sync edit fields when task prop changes
  useEffect(() => {
    setEditDesc(task.description);
    setEditRepo(task.repo_url ?? "");
  }, [task.description, task.repo_url]);

  const canEdit = task.status === "open" || task.status === "failed" || task.status === "done";
  const canRequeue = task.status === "failed" || task.status === "done";
  const canDelete = task.status !== "in_progress" && task.status !== "claimed";

  async function saveEdit() {
    if (!task.id) return;
    setBusy(true); setErr("");
    try {
      const body: Record<string, unknown> = {};
      if (editDesc.trim() !== task.description) body.description = editDesc.trim();
      const repoVal = editRepo.trim();
      if (repoVal !== (task.repo_url ?? "")) {
        body.repo_url = repoVal === "" ? null : repoVal;
      }
      if (Object.keys(body).length === 0) { setEditing(false); return; }
      const res = await fetch(`/api/tasks/${task.id}`, {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
      });
      if (!res.ok) throw new Error(await res.text());
      setEditing(false);
      onUpdated();
    } catch (e) { setErr(String(e)); }
    finally { setBusy(false); }
  }

  async function handleRequeue() {
    if (!task.id) return;
    setBusy(true); setErr("");
    try {
      const res = await fetch(`/api/tasks/${task.id}/requeue`, { method: "POST" });
      if (!res.ok) throw new Error(await res.text());
      onUpdated();
    } catch (e) { setErr(String(e)); }
    finally { setBusy(false); }
  }

  async function handleDelete() {
    if (!task.id || !confirm("Delete this task?")) return;
    setBusy(true); setErr("");
    try {
      const res = await fetch(`/api/tasks/${task.id}`, { method: "DELETE" });
      if (!res.ok && res.status !== 204) throw new Error(await res.text());
      onDeleted();
    } catch (e) { setErr(String(e)); }
    finally { setBusy(false); }
  }

  const actionBtn = (label: string, onClick: () => void, color = "#21262d", textColor = "#c9d1d9") => (
    <button onClick={onClick} disabled={busy} style={{
      background: color, color: textColor, border: "1px solid #30363d",
      borderRadius: "5px", padding: "4px 10px", cursor: "pointer", fontSize: "12px",
      opacity: busy ? 0.5 : 1,
    }}>{label}</button>
  );

  return (
    <div style={{
      position: "fixed",
      top: 0,
      right: 0,
      width: "520px",
      height: "100vh",
      background: "#0d1117",
      borderLeft: "1px solid #30363d",
      display: "flex",
      flexDirection: "column",
      zIndex: 100,
      overflowY: "auto",
    }}>
      {/* Header */}
      <div style={{
        padding: "16px 20px",
        borderBottom: "1px solid #21262d",
        position: "sticky",
        top: 0,
        background: "#0d1117",
        zIndex: 1,
      }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start" }}>
          <div style={{ flex: 1, minWidth: 0 }}>
            {editing ? (
              <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
                <input
                  value={editDesc}
                  onChange={(e) => setEditDesc(e.target.value)}
                  style={{ ...s.input, width: "100%", boxSizing: "border-box" as const }}
                  placeholder="Description"
                />
                <input
                  value={editRepo}
                  onChange={(e) => setEditRepo(e.target.value)}
                  style={{ ...s.input, width: "100%", boxSizing: "border-box" as const }}
                  placeholder="Repo URL (leave blank to clear)"
                />
                <div style={{ display: "flex", gap: "6px" }}>
                  {actionBtn("Save", saveEdit, "#238636", "#fff")}
                  {actionBtn("Cancel", () => setEditing(false))}
                </div>
                {err && <div style={s.error}>{err}</div>}
              </div>
            ) : (
              <>
                <div style={{ fontSize: "14px", color: "#f0f6fc", fontWeight: "bold" }}>
                  {task.description}
                </div>
                <div style={{ marginTop: "6px", display: "flex", gap: "8px", flexWrap: "wrap" as const, alignItems: "center" }}>
                  <span style={s.badge(task.status)}>{task.status}</span>
                  {task.claimed_by && (
                    <span style={{ fontSize: "11px", color: "#8b949e" }}>by {task.claimed_by}</span>
                  )}
                  {task.repo_url && (
                    <a href={task.repo_url} target="_blank" rel="noreferrer"
                      style={{ fontSize: "11px", color: "#58a6ff" }}>
                      {task.repo_url.replace("https://github.com/", "")}
                    </a>
                  )}
                </div>
                {(task.branch_name || task.pr_url) && (
                  <div style={{ marginTop: "4px", display: "flex", gap: "12px" }}>
                    {task.branch_name && (
                      <span style={{ fontSize: "11px", color: "#58a6ff" }}>⎇ {task.branch_name}</span>
                    )}
                    {task.pr_url && (
                      <a href={task.pr_url} target="_blank" rel="noreferrer"
                        style={{ fontSize: "11px", color: "#3fb950" }}>PR ↗</a>
                    )}
                  </div>
                )}
                {/* Action buttons */}
                <div style={{ marginTop: "10px", display: "flex", gap: "6px", flexWrap: "wrap" as const }}>
                  {canEdit && actionBtn("Edit", () => setEditing(true))}
                  {canRequeue && actionBtn("Requeue", handleRequeue, "#1a3a5c", "#58a6ff")}
                  {canDelete && actionBtn("Delete", handleDelete, "#3a1a1a", "#f85149")}
                </div>
                {err && <div style={{ ...s.error, marginTop: "4px" }}>{err}</div>}
              </>
            )}
          </div>
          <button onClick={onClose} style={{
            background: "none", border: "none", color: "#8b949e",
            cursor: "pointer", fontSize: "18px", lineHeight: 1, padding: "2px 6px", flexShrink: 0,
          }}>✕</button>
        </div>
      </div>

      {/* System logs */}
      {logs.length > 0 && (
        <div style={{ padding: "12px 20px", borderBottom: "1px solid #21262d" }}>
          <div style={s.sectionTitle}>System Logs ({logs.length} lines)</div>
          <div style={{
            background: "#010409",
            border: "1px solid #21262d",
            borderRadius: "6px",
            padding: "10px 12px",
            maxHeight: "180px",
            overflowY: "auto",
            fontFamily: "monospace",
            fontSize: "11px",
            color: "#58a6ff",
            display: "flex",
            flexDirection: "column",
            gap: "1px",
          }}>
            {logs.map((line, i) => (
              <div key={i} style={{ whiteSpace: "pre-wrap", wordBreak: "break-all", color: line.includes("FATAL") || line.includes("ERROR") ? "#f85149" : line.includes("WARN") ? "#d29922" : "#58a6ff" }}>
                {line}
              </div>
            ))}
          </div>
        </div>
      )}

      {/* Pipeline events */}
      <div style={{ padding: "16px 20px", borderBottom: "1px solid #21262d" }}>
        <div style={s.sectionTitle}>Pipeline Events ({events.length})</div>
        {events.length === 0 ? (
          <div style={{ fontSize: "12px", color: "#6e7681" }}>No events recorded yet.</div>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
            {events.map((ev, i) => (
              <div key={i} style={{ display: "flex", alignItems: "baseline", gap: "8px", fontSize: "12px" }}>
                <span style={{ color: "#6e7681", flexShrink: 0 }}>
                  {new Date(ev.timestamp).toLocaleTimeString()}
                </span>
                <span style={{ ...s.badge(ev.status), fontSize: "10px" }}>{ev.status}</span>
                <span style={{ color: "#c9d1d9" }}>{ev.stage}</span>
                {ev.error && (
                  <span style={{ color: "#f85149", flex: 1, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                    — {ev.error}
                  </span>
                )}
              </div>
            ))}
          </div>
        )}
      </div>

      {/* Conversation */}
      <div style={{ padding: "16px 20px", flex: 1 }}>
        <div style={s.sectionTitle}>Conversation ({convTurns.length} turns)</div>
        {convTurns.length === 0 ? (
          <div style={{ fontSize: "12px", color: "#6e7681" }}>No conversation turns yet.</div>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: "10px" }}>
            {convTurns.map((turn, i) => (
              <div key={i} style={{
                display: "flex",
                flexDirection: "column",
                alignItems: turn.role === "user" ? "flex-end" : "flex-start",
              }}>
                <div style={{ fontSize: "11px", color: "#6e7681", marginBottom: "2px" }}>
                  {turn.role} · {new Date(turn.timestamp).toLocaleTimeString()}
                </div>
                <div style={{
                  background: turn.role === "user" ? "#1a3a5c"
                    : turn.role === "assistant" ? "#1c2128"
                    : "#21262d",
                  border: "1px solid #30363d",
                  borderRadius: "6px",
                  padding: "8px 12px",
                  maxWidth: "90%",
                  fontSize: "12px",
                  whiteSpace: "pre-wrap",
                  wordBreak: "break-word",
                }}>
                  {turn.content}
                </div>
              </div>
            ))}
            <div ref={convEndRef} />
          </div>
        )}
      </div>
    </div>
  );
}

// ── App ───────────────────────────────────────────────────────────────────────

const API = "";
const MAX_CONV_TURNS = 200;

export default function App() {
  const [tasks, setTasks] = useState<Task[]>([]);
  const [failures, setFailures] = useState<PipelineEvent[]>([]);
  const [newDesc, setNewDesc] = useState("");
  const [newRepo, setNewRepo] = useState("");
  const [addError, setAddError] = useState("");
  const [loading, setLoading] = useState(false);
  const [lastRefresh, setLastRefresh] = useState<Date>(new Date());

  // Conversation log: keyed by task_id (for the detail panel) and agent_id (for agent panel)
  const [convByTask, setConvByTask] = useState<Map<string, ConversationTurn[]>>(new Map());
  const [convByAgent, setConvByAgent] = useState<Map<string, ConversationTurn[]>>(new Map());
  const [logsByTask, setLogsByTask] = useState<Map<string, string[]>>(new Map());
  const [agentStatuses, setAgentStatuses] = useState<Map<string, AgentStatusEvent>>(new Map());
  const [selectedAgent, setSelectedAgent] = useState<string | null>(null);
  const logEndRef = useRef<HTMLDivElement | null>(null);

  // Task detail panel
  const [selectedTask, setSelectedTask] = useState<Task | null>(null);
  const [taskEvents, setTaskEvents] = useState<PipelineEvent[]>([]);

  const fetchTaskEvents = useCallback(async (taskId: string) => {
    try {
      const data = await fetch(`${API}/api/tasks/${taskId}/events`).then((r) => r.json());
      setTaskEvents(Array.isArray(data) ? data : []);
    } catch {
      setTaskEvents([]);
    }
  }, []);

  const openTask = useCallback(async (task: Task) => {
    setSelectedTask(task);
    if (task.id) await fetchTaskEvents(task.id);
  }, [fetchTaskEvents]);

  // Keep task detail panel events up-to-date via WS
  const handleWsEvent = useCallback((event: WsEvent) => {
    switch (event.type) {
      case "conversation_turn": {
        const turn = event;
        setConvByAgent((prev) => {
          const next = new Map(prev);
          const turns = next.get(turn.agent_id) ?? [];
          next.set(turn.agent_id, [...turns, turn].slice(-MAX_CONV_TURNS));
          return next;
        });
        setConvByTask((prev) => {
          const next = new Map(prev);
          const turns = next.get(turn.task_id) ?? [];
          next.set(turn.task_id, [...turns, turn].slice(-MAX_CONV_TURNS));
          return next;
        });
        setSelectedAgent((prev) => prev ?? turn.agent_id);
        break;
      }
      case "task_update": {
        const upd = event;
        if (upd.status === "deleted") {
          setTasks((prev) => prev.filter((t) => t.id !== upd.task_id));
          setSelectedTask((prev) => prev?.id === upd.task_id ? null : prev);
        } else {
          setTasks((prev) =>
            prev.map((t) =>
              t.id === upd.task_id
                ? { ...t, status: upd.status as Task["status"], pr_url: upd.pr_url, branch_name: upd.branch_name }
                : t
            )
          );
          setSelectedTask((prev) =>
            prev?.id === upd.task_id
              ? { ...prev, status: upd.status as Task["status"], pr_url: upd.pr_url, branch_name: upd.branch_name }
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
          setFailures((prev) => [event, ...prev].slice(0, 50));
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
          const existing = next.get(event.task_id) ?? [];
          next.set(event.task_id, [...existing, ...event.lines].slice(-500));
          return next;
        });
        break;
      }
    }
  }, []);

  const wsStatus = useWebSocket(handleWsEvent);

  // Auto-scroll agent conversation log
  useEffect(() => {
    logEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [convByAgent, selectedAgent]);

  const fetchAll = useCallback(async () => {
    setLoading(true);
    try {
      const [t, f] = await Promise.all([
        fetch(`${API}/api/tasks`).then((r) => r.json()),
        fetch(`${API}/api/events/failures`).then((r) => r.json()),
      ]);
      setTasks(Array.isArray(t) ? t : []);
      setFailures(Array.isArray(f) ? f : []);
      setLastRefresh(new Date());
    } catch {
      // API not available yet
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    fetchAll();
    const interval = setInterval(fetchAll, 15000);
    return () => clearInterval(interval);
  }, [fetchAll]);

  async function addTask(e: { preventDefault(): void }) {
    e.preventDefault();
    setAddError("");
    if (!newDesc.trim()) return;
    try {
      const body: { description: string; repo_url?: string } = { description: newDesc.trim() };
      if (newRepo.trim()) body.repo_url = newRepo.trim();
      const res = await fetch(`${API}/api/tasks`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
      });
      if (!res.ok) throw new Error(await res.text());
      setNewDesc("");
      setNewRepo("");
      await fetchAll();
    } catch (err: unknown) {
      setAddError(String(err));
    }
  }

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

  return (
    <div style={s.app}>
      {/* Header */}
      <div style={s.header}>
        <span style={s.title}>Clutter — Agent Orchestration Dashboard</span>
        <div style={{ display: "flex", gap: "12px", alignItems: "center" }}>
          <span style={{
            display: "inline-block",
            width: "8px",
            height: "8px",
            borderRadius: "50%",
            background: wsStatus === "open" ? "#3fb950" : wsStatus === "connecting" ? "#d29922" : "#f85149",
          }} />
          <span style={{ fontSize: "12px", color: "#8b949e" }}>
            {wsStatus === "open" ? "live" : wsStatus === "connecting" ? "connecting…" : "disconnected"}
          </span>
          <span style={{ fontSize: "12px", color: "#8b949e" }}>
            {loading ? "refreshing…" : `updated ${lastRefresh.toLocaleTimeString()}`}
          </span>
          <button style={s.refreshBtn} onClick={fetchAll}>Refresh</button>
        </div>
      </div>

      {/* Summary row */}
      <div style={{ display: "flex", gap: "16px", marginBottom: "28px" }}>
        {([ ["Open", counts.open, "open"], ["Active", counts.active, "in_progress"],
            ["Done", counts.done, "done"], ["Failed", counts.failed, "failed"] ] as const).map(
          ([label, count, status]) => (
            <div key={label} style={{
              background: "#161b22", border: "1px solid #30363d",
              borderRadius: "8px", padding: "16px 24px", textAlign: "center", minWidth: "100px",
            }}>
              <div style={{ fontSize: "28px", fontWeight: "bold", color: badgeFg(status) }}>{count}</div>
              <div style={{ fontSize: "12px", color: "#8b949e", marginTop: "4px" }}>{label}</div>
            </div>
          )
        )}
      </div>

      {/* Two-column layout: tasks + live agents */}
      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "24px", marginBottom: "32px" }}>

        {/* Task queue */}
        <div>
          <div style={s.sectionTitle}>Task Queue ({tasks.length})</div>
          <table style={s.table}>
            <thead>
              <tr>
                <th style={s.th}>Status</th>
                <th style={s.th}>Description</th>
                <th style={s.th}>Repo</th>
                <th style={s.th}>Agent</th>
                <th style={s.th}>Branch / PR</th>
              </tr>
            </thead>
            <tbody>
              {tasks.length === 0 ? (
                <tr><td style={{ ...s.td, color: "#8b949e" }} colSpan={5}>No tasks yet.</td></tr>
              ) : tasks.map((t, i) => (
                <tr
                  key={t.id ?? i}
                  onClick={() => openTask(t)}
                  style={{
                    cursor: "pointer",
                    background: selectedTask?.id === t.id ? "#1c2128" : "transparent",
                  }}
                >
                  <td style={s.td}><span style={s.badge(t.status)}>{t.status}</span></td>
                  <td style={{ ...s.td, maxWidth: "180px", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                    {t.description}
                  </td>
                  <td style={{ ...s.td, fontSize: "12px", maxWidth: "120px", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                    {t.repo_url
                      ? <a href={t.repo_url} target="_blank" rel="noreferrer"
                          onClick={(e) => e.stopPropagation()}
                          style={{ color: "#58a6ff" }}>
                          {t.repo_url.replace("https://github.com/", "")}
                        </a>
                      : <span style={{ color: "#6e7681" }}>—</span>}
                  </td>
                  <td style={{ ...s.td, color: "#8b949e" }}>{t.claimed_by ?? "—"}</td>
                  <td style={{ ...s.td, fontSize: "12px" }}>
                    {t.branch_name && <div style={{ color: "#58a6ff" }}>{t.branch_name}</div>}
                    {t.pr_url && <a href={t.pr_url} target="_blank" rel="noreferrer"
                      onClick={(e) => e.stopPropagation()}
                      style={{ color: "#3fb950" }}>PR ↗</a>}
                    {!t.branch_name && !t.pr_url && "—"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>

          {/* Add task */}
          <div style={{ marginTop: "16px" }}>
            <form onSubmit={addTask} style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
              <div style={{ display: "flex", alignItems: "center" }}>
                <input
                  style={s.input}
                  value={newDesc}
                  onChange={(e) => setNewDesc(e.target.value)}
                  placeholder="Task description…"
                />
                <button type="submit" style={s.button}>+ Add</button>
              </div>
              <input
                style={{ ...s.input, width: "356px" }}
                value={newRepo}
                onChange={(e) => setNewRepo(e.target.value)}
                placeholder="Repository URL (e.g. https://github.com/org/repo)"
              />
            </form>
            {addError && <div style={s.error}>{addError}</div>}
          </div>
        </div>

        {/* Agent cards */}
        <div>
          <div style={s.sectionTitle}>Agents ({agents.length})</div>
          {agents.length === 0 ? (
            <div style={{ color: "#8b949e", fontSize: "13px" }}>No agents active yet.</div>
          ) : (
            <div style={{ display: "flex", flexDirection: "column", gap: "8px" }}>
              {agents.map((agentId) => {
                const st = agentStatuses.get(agentId);
                const turns = convByAgent.get(agentId)?.length ?? 0;
                return (
                  <div
                    key={agentId}
                    onClick={() => setSelectedAgent(agentId)}
                    style={{
                      background: selectedAgent === agentId ? "#1c2128" : "#161b22",
                      border: `1px solid ${selectedAgent === agentId ? "#58a6ff" : "#30363d"}`,
                      borderRadius: "8px",
                      padding: "12px 16px",
                      cursor: "pointer",
                    }}
                  >
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                      <span style={{ color: "#f0f6fc", fontWeight: "bold" }}>{agentId}</span>
                      <span style={s.badge(st?.status ?? "idle")}>{st?.status ?? "idle"}</span>
                    </div>
                    {st?.current_step && (
                      <div style={{ fontSize: "12px", color: "#8b949e", marginTop: "4px", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                        {st.current_step}
                      </div>
                    )}
                    <div style={{ fontSize: "11px", color: "#6e7681", marginTop: "4px" }}>
                      {turns} conversation turn{turns !== 1 ? "s" : ""}
                      {st?.iteration ? ` · iteration ${st.iteration}` : ""}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>

      {/* Live agent conversation log (agent-centric view) */}
      {selectedAgent && !selectedTask && (
        <div style={s.section}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "8px" }}>
            <div style={s.sectionTitle}>
              Conversation — {selectedAgent}
              <span style={{ marginLeft: "8px", color: "#6e7681" }}>({activeConvAgent.length} turns)</span>
            </div>
            <button style={s.refreshBtn} onClick={() => setConvByAgent((p) => { const n = new Map(p); n.delete(selectedAgent); return n; })}>
              Clear
            </button>
          </div>
          <div style={{
            background: "#161b22",
            border: "1px solid #30363d",
            borderRadius: "8px",
            padding: "16px",
            height: "400px",
            overflowY: "auto",
            display: "flex",
            flexDirection: "column",
            gap: "10px",
          }}>
            {activeConvAgent.length === 0 ? (
              <div style={{ color: "#6e7681", fontSize: "12px" }}>No conversation yet. Turns will appear here in real-time.</div>
            ) : activeConvAgent.map((turn, i) => (
              <div key={i} style={{
                display: "flex",
                flexDirection: "column",
                alignItems: turn.role === "user" ? "flex-end" : "flex-start",
              }}>
                <div style={{ fontSize: "11px", color: "#6e7681", marginBottom: "2px" }}>
                  {turn.role} · {new Date(turn.timestamp).toLocaleTimeString()}
                </div>
                <div style={{
                  background: turn.role === "user" ? "#1a3a5c"
                    : turn.role === "assistant" ? "#1c2128"
                    : "#21262d",
                  border: "1px solid #30363d",
                  borderRadius: "6px",
                  padding: "8px 12px",
                  maxWidth: "80%",
                  fontSize: "13px",
                  whiteSpace: "pre-wrap",
                  wordBreak: "break-word",
                }}>
                  {turn.content}
                </div>
              </div>
            ))}
            <div ref={logEndRef} />
          </div>
        </div>
      )}

      {/* Recent failures */}
      {failures.length > 0 && (
        <div style={s.section}>
          <div style={{ ...s.sectionTitle, color: "#f85149" }}>
            Recent Failures (last 24h)
          </div>
          <table style={s.table}>
            <thead>
              <tr>
                <th style={s.th}>Agent</th>
                <th style={s.th}>Stage</th>
                <th style={s.th}>Error</th>
                <th style={s.th}>Time</th>
              </tr>
            </thead>
            <tbody>
              {failures.map((ev, i) => (
                <tr key={i}>
                  <td style={s.td}>{ev.agent_id}</td>
                  <td style={s.td}>{ev.stage}</td>
                  <td style={{ ...s.td, color: "#f85149", fontSize: "12px" }}>{ev.error ?? "—"}</td>
                  <td style={{ ...s.td, color: "#8b949e", fontSize: "12px" }}>
                    {new Date(ev.timestamp).toLocaleTimeString()}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {/* Task detail side panel */}
      {selectedTask && (
        <TaskDetail
          task={selectedTask}
          events={taskEvents}
          convTurns={taskConvTurns}
          logs={taskLogs}
          onClose={() => { setSelectedTask(null); setTaskEvents([]); }}
          onUpdated={() => {
            fetchAll();
            if (selectedTask.id) fetchTaskEvents(selectedTask.id);
          }}
          onDeleted={() => {
            setSelectedTask(null);
            setTaskEvents([]);
            fetchAll();
          }}
        />
      )}
    </div>
  );
}
