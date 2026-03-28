import { useState } from "react";
import { Search, Bot, User, Terminal, Sparkles, Type } from "lucide-react";
import { Button, Input, Card, CardContent, Badge } from "@clutter/ui";
import { useKnowledgeSearch } from "@/hooks/use-knowledge";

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

export function KnowledgeSearch() {
  const [query, setQuery] = useState("");
  const { results, searching, searched, search, mode } = useKnowledgeSearch();

  function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    search(query);
  }

  return (
    <div>
      <h2 className="text-xs uppercase tracking-widest text-muted-foreground mb-3">
        Knowledge Search
      </h2>
      <form onSubmit={handleSubmit} className="flex gap-2 mb-4">
        <Input
          className="flex-1"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Search agent knowledge..."
        />
        <Button type="submit" disabled={searching || !query.trim()}>
          <Search className="w-4 h-4 mr-2" />
          {searching ? "..." : "Search"}
        </Button>
      </form>

      {searched && (
        <div className="flex items-center gap-2 mb-3">
          {mode === "semantic" ? (
            <span className="inline-flex items-center gap-1 text-xs text-primary">
              <Sparkles className="w-3 h-3" /> Semantic results
            </span>
          ) : (
            <span className="inline-flex items-center gap-1 text-xs text-muted-foreground">
              <Type className="w-3 h-3" /> Keyword results
            </span>
          )}
          <span className="text-xs text-muted-foreground">({results.length} found)</span>
        </div>
      )}

      {searched && results.length === 0 && (
        <p className="text-sm text-muted-foreground">No results found.</p>
      )}

      {results.length > 0 && (
        <div className="space-y-3">
          {results.map((chunk, i) => (
            <Card key={i}>
              <CardContent className="p-4">
                <p className="text-sm leading-relaxed line-clamp-4 whitespace-pre-wrap break-words">
                  {chunk.content}
                </p>
                <div className="mt-3 flex gap-2 flex-wrap items-center">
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
              </CardContent>
            </Card>
          ))}
        </div>
      )}
    </div>
  );
}
