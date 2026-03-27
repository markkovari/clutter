import { useState } from "react";
import { Search } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Card, CardContent } from "@/components/ui/card";
import { Badge } from "@/components/ui/badge";
import { api } from "@/lib/api";
import type { KnowledgeChunk } from "@/lib/types";

export function KnowledgeSearch() {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<KnowledgeChunk[]>([]);
  const [searching, setSearching] = useState(false);
  const [searched, setSearched] = useState(false);

  async function handleSearch(e: { preventDefault(): void }) {
    e.preventDefault();
    if (!query.trim()) return;
    setSearching(true);
    try {
      const data = await api.knowledge.search(query.trim());
      setResults(data);
      setSearched(true);
    } catch {
      setResults([]);
      setSearched(true);
    } finally {
      setSearching(false);
    }
  }

  return (
    <div>
      <h2 className="text-xs uppercase tracking-widest text-muted-foreground mb-3">Knowledge Search</h2>
      <form onSubmit={handleSearch} className="flex gap-2 mb-4">
        <Input
          className="flex-1"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Search agent knowledge..."
        />
        <Button type="submit" disabled={searching}>
          <Search className="w-4 h-4 mr-2" />
          {searching ? "..." : "Search"}
        </Button>
      </form>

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
                  <span className="text-xs text-muted-foreground">
                    {new Date(chunk.created_at).toLocaleDateString()}
                  </span>
                  <span className="text-xs text-muted-foreground">{chunk.source}</span>
                  {chunk.tags.map((tag) => (
                    <Badge key={tag} variant="claimed" className="text-[10px] px-1.5 py-0">{tag}</Badge>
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
