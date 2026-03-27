import { useState, useCallback } from "react";
import { api } from "@/api/client";
import type { KnowledgeChunk } from "@clutter/types";

export function useKnowledgeSearch() {
  const [results, setResults] = useState<KnowledgeChunk[]>([]);
  const [searching, setSearching] = useState(false);
  const [searched, setSearched] = useState(false);

  const search = useCallback(async (query: string) => {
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
  }, []);

  return { results, searching, searched, search };
}
