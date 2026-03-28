import { useState, useCallback } from "react";
import { api } from "@/api/client";
import type { KnowledgeChunk } from "@clutter/types";

export function useKnowledgeSearch() {
  const [results, setResults] = useState<KnowledgeChunk[]>([]);
  const [searching, setSearching] = useState(false);
  const [searched, setSearched] = useState(false);
  const [mode, setMode] = useState<"semantic" | "keyword">("semantic");

  const search = useCallback(async (query: string) => {
    if (!query.trim()) return;
    setSearching(true);
    try {
      // Try semantic search first (uses vector embeddings)
      const data = await api.knowledge.semantic(query.trim());
      if (data.length > 0) {
        setResults(data);
        setMode("semantic");
      } else {
        // Fall back to keyword search
        const kwData = await api.knowledge.search(query.trim());
        setResults(kwData);
        setMode("keyword");
      }
      setSearched(true);
    } catch {
      // If semantic endpoint fails entirely, try keyword
      try {
        const kwData = await api.knowledge.search(query.trim());
        setResults(kwData);
        setMode("keyword");
        setSearched(true);
      } catch {
        setResults([]);
        setSearched(true);
      }
    } finally {
      setSearching(false);
    }
  }, []);

  return { results, searching, searched, search, mode };
}

export function useKnowledgeBrowser() {
  const [items, setItems] = useState<KnowledgeChunk[]>([]);
  const [total, setTotal] = useState(0);
  const [loading, setLoading] = useState(false);

  const browse = useCallback(
    async (params: {
      agent_id?: string;
      role?: string;
      tag?: string;
      limit?: number;
      offset?: number;
    }) => {
      setLoading(true);
      try {
        const data = await api.knowledge.browse(params);
        setItems(data.items);
        setTotal(data.total);
      } catch {
        setItems([]);
        setTotal(0);
      } finally {
        setLoading(false);
      }
    },
    [],
  );

  const deleteChunk = useCallback(async (id: string) => {
    await api.knowledge.delete(id);
  }, []);

  return { items, total, loading, browse, deleteChunk };
}
