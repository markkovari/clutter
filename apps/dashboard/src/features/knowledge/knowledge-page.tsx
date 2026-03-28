import { useState } from "react";
import { Search, List } from "lucide-react";
import { cn } from "@clutter/ui";
import { KnowledgeSearch } from "./knowledge-search";
import { KnowledgeBrowser } from "./knowledge-browser";

type Tab = "search" | "browse";

export function KnowledgePage() {
  const [tab, setTab] = useState<Tab>("search");

  return (
    <div>
      <div className="flex gap-1 mb-4">
        <button
          onClick={() => setTab("search")}
          className={cn(
            "flex items-center gap-1.5 px-3 py-2 rounded-lg text-sm font-medium transition-colors cursor-pointer min-h-[44px]",
            tab === "search"
              ? "bg-primary text-primary-foreground"
              : "bg-muted text-muted-foreground hover:text-foreground hover:bg-accent",
          )}
        >
          <Search className="w-3.5 h-3.5" />
          Search
        </button>
        <button
          onClick={() => setTab("browse")}
          className={cn(
            "flex items-center gap-1.5 px-3 py-2 rounded-lg text-sm font-medium transition-colors cursor-pointer min-h-[44px]",
            tab === "browse"
              ? "bg-primary text-primary-foreground"
              : "bg-muted text-muted-foreground hover:text-foreground hover:bg-accent",
          )}
        >
          <List className="w-3.5 h-3.5" />
          Browse
        </button>
      </div>

      {tab === "search" && <KnowledgeSearch />}
      {tab === "browse" && <KnowledgeBrowser />}
    </div>
  );
}
