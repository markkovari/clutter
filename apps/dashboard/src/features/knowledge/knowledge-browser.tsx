import { useEffect, useState } from "react";
import { Trash2, ChevronLeft, ChevronRight, Bot, User, Terminal, Filter } from "lucide-react";
import { Button, Input, Card, CardContent, Badge } from "@clutter/ui";
import { useKnowledgeBrowser } from "@/hooks/use-knowledge";

function RoleIcon({ role }: { role: string | null }) {
  switch (role) {
    case "assistant":
      return <Bot className="w-3.5 h-3.5 text-primary" />;
    case "user":
      return <User className="w-3.5 h-3.5 text-muted-foreground" />;
    default:
      return <Terminal className="w-3.5 h-3.5 text-muted-foreground" />;
  }
}

function extractId(id: unknown): string | null {
  if (!id) return null;
  if (typeof id === "string") return id;
  if (typeof id === "object" && id !== null) {
    const obj = id as Record<string, unknown>;
    if (typeof obj.id === "object" && obj.id !== null) {
      const inner = obj.id as Record<string, string>;
      return inner.String ?? null;
    }
    if (typeof obj.id === "string") return obj.id;
  }
  return null;
}

const PAGE_SIZE = 20;

export function KnowledgeBrowser() {
  const { items, total, loading, browse, deleteChunk } = useKnowledgeBrowser();
  const [agentFilter, setAgentFilter] = useState("");
  const [roleFilter, setRoleFilter] = useState("");
  const [tagFilter, setTagFilter] = useState("");
  const [page, setPage] = useState(0);
  const [showFilters, setShowFilters] = useState(false);

  function doFetch(p = page) {
    browse({
      agent_id: agentFilter || undefined,
      role: roleFilter || undefined,
      tag: tagFilter || undefined,
      limit: PAGE_SIZE,
      offset: p * PAGE_SIZE,
    });
  }

  useEffect(() => {
    doFetch(0);
    setPage(0);
  }, [agentFilter, roleFilter, tagFilter]);

  useEffect(() => {
    doFetch();
  }, [page]);

  async function handleDelete(id: unknown) {
    const recordId = extractId(id);
    if (!recordId) return;
    if (!confirm("Delete this knowledge chunk?")) return;
    await deleteChunk(recordId);
    doFetch();
  }

  const totalPages = Math.ceil(total / PAGE_SIZE);

  return (
    <div>
      <div className="flex items-center justify-between mb-3">
        <h2 className="text-xs uppercase tracking-widest text-muted-foreground">
          Knowledge Browser ({total} entries)
        </h2>
        <Button
          variant="secondary"
          size="sm"
          onClick={() => setShowFilters(!showFilters)}
        >
          <Filter className="w-3.5 h-3.5 mr-1" />
          {showFilters ? "Hide" : "Filters"}
        </Button>
      </div>

      {showFilters && (
        <div className="grid grid-cols-1 md:grid-cols-3 gap-2 mb-4">
          <Input
            value={agentFilter}
            onChange={(e) => setAgentFilter(e.target.value)}
            placeholder="Filter by agent..."
          />
          <Input
            value={roleFilter}
            onChange={(e) => setRoleFilter(e.target.value)}
            placeholder="Filter by role..."
          />
          <Input
            value={tagFilter}
            onChange={(e) => setTagFilter(e.target.value)}
            placeholder="Filter by tag..."
          />
        </div>
      )}

      {loading && <p className="text-sm text-muted-foreground">Loading...</p>}

      {!loading && items.length === 0 && (
        <p className="text-sm text-muted-foreground">No knowledge entries found.</p>
      )}

      <div className="space-y-2">
        {items.map((chunk, i) => (
          <Card key={i}>
            <CardContent className="p-3">
              <div className="flex gap-2">
                <div className="flex-1 min-w-0">
                  <p className="text-sm leading-relaxed line-clamp-3 whitespace-pre-wrap break-words">
                    {chunk.content}
                  </p>
                  <div className="mt-2 flex gap-2 flex-wrap items-center">
                    {chunk.kind && (
                      <Badge
                        variant={
                          chunk.kind === "build_recipe" ? "claimed"
                          : chunk.kind === "error_fix" ? "in_progress"
                          : chunk.kind === "convention" ? "done"
                          : "default"
                        }
                        className="text-[10px] px-1.5 py-0"
                      >
                        {chunk.kind.replace("_", " ")}
                      </Badge>
                    )}
                    {chunk.agent_id && (
                      <span className="inline-flex items-center gap-1 text-xs text-muted-foreground">
                        <RoleIcon role={chunk.role} />
                        {chunk.agent_id}
                      </span>
                    )}
                    {chunk.role && (
                      <Badge
                        variant={chunk.role === "assistant" ? "claimed" : "default"}
                        className="text-[10px] px-1.5 py-0"
                      >
                        {chunk.role}
                      </Badge>
                    )}
                    <span className="text-xs text-muted-foreground">{chunk.source}</span>
                    <span className="text-xs text-muted-foreground">
                      {new Date(chunk.created_at).toLocaleDateString()}
                    </span>
                    {chunk.tags.map((tag) => (
                      <Badge key={tag} variant="default" className="text-[10px] px-1.5 py-0">
                        {tag}
                      </Badge>
                    ))}
                  </div>
                </div>
                <Button
                  variant="ghost"
                  size="sm"
                  className="shrink-0 h-8 w-8 text-muted-foreground hover:text-destructive"
                  onClick={() => handleDelete(chunk.id)}
                >
                  <Trash2 className="w-3.5 h-3.5" />
                </Button>
              </div>
            </CardContent>
          </Card>
        ))}
      </div>

      {/* Pagination */}
      {totalPages > 1 && (
        <div className="flex items-center justify-center gap-3 mt-4">
          <Button
            variant="secondary"
            size="sm"
            disabled={page === 0}
            onClick={() => setPage((p) => p - 1)}
          >
            <ChevronLeft className="w-4 h-4" />
          </Button>
          <span className="text-sm text-muted-foreground">
            {page + 1} / {totalPages}
          </span>
          <Button
            variant="secondary"
            size="sm"
            disabled={page >= totalPages - 1}
            onClick={() => setPage((p) => p + 1)}
          >
            <ChevronRight className="w-4 h-4" />
          </Button>
        </div>
      )}
    </div>
  );
}
