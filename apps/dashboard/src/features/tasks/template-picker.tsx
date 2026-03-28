import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Zap, Plus, Trash2, ChevronDown } from "lucide-react";
import { Button, Input, cn } from "@clutter/ui";
import { api } from "@/api/client";
import type { TaskTemplate } from "@clutter/types";

interface TemplatePickerProps {
  projectId: string;
  onSelect: (description: string) => void;
}

export function TemplatePicker({ projectId, onSelect }: TemplatePickerProps) {
  const qc = useQueryClient();
  const { data: templates = [] } = useQuery<TaskTemplate[]>({
    queryKey: ["templates", projectId],
    queryFn: () => api.projects.templates(projectId),
  });

  const [expanded, setExpanded] = useState(false);
  const [showAdd, setShowAdd] = useState(false);
  const [name, setName] = useState("");
  const [desc, setDesc] = useState("");

  async function handleCreate() {
    if (!name.trim() || !desc.trim()) return;
    await api.projects.createTemplate(projectId, name.trim(), desc.trim());
    setName("");
    setDesc("");
    setShowAdd(false);
    qc.invalidateQueries({ queryKey: ["templates", projectId] });
  }

  function extractId(id: unknown): string | null {
    if (!id) return null;
    if (typeof id === "string") return id;
    if (typeof id === "object" && id !== null) {
      const obj = id as Record<string, unknown>;
      if (typeof obj.id === "object" && obj.id !== null) {
        return (obj.id as Record<string, string>).String ?? null;
      }
      if (typeof obj.id === "string") return obj.id;
    }
    return null;
  }

  async function handleDelete(template: TaskTemplate) {
    const rid = extractId(template.id);
    if (!rid) return;
    await api.projects.deleteTemplate(rid);
    qc.invalidateQueries({ queryKey: ["templates", projectId] });
  }

  if (templates.length === 0 && !expanded) {
    return (
      <button
        onClick={() => { setExpanded(true); setShowAdd(true); }}
        className="text-xs text-muted-foreground hover:text-foreground transition-colors cursor-pointer flex items-center gap-1 mb-2"
      >
        <Zap className="w-3 h-3" />
        Add task templates for quick creation
      </button>
    );
  }

  return (
    <div className="mb-3">
      <button
        onClick={() => setExpanded(!expanded)}
        className="text-xs text-muted-foreground hover:text-foreground transition-colors cursor-pointer flex items-center gap-1 mb-1"
      >
        <Zap className="w-3 h-3" />
        Templates ({templates.length})
        <ChevronDown className={cn("w-3 h-3 transition-transform", expanded && "rotate-180")} />
      </button>

      {expanded && (
        <div className="space-y-1 mb-2">
          {templates.map((t, i) => (
            <div
              key={i}
              className="flex items-center gap-2 group"
            >
              <button
                onClick={() => onSelect(t.description)}
                className="flex-1 text-left text-xs px-2 py-1.5 rounded bg-muted hover:bg-accent transition-colors cursor-pointer truncate"
                title={t.description}
              >
                <span className="font-medium">{t.name}</span>
                <span className="text-muted-foreground ml-2">{t.description.slice(0, 50)}...</span>
              </button>
              <button
                onClick={() => handleDelete(t)}
                className="opacity-0 group-hover:opacity-100 text-muted-foreground hover:text-destructive transition-opacity cursor-pointer"
              >
                <Trash2 className="w-3 h-3" />
              </button>
            </div>
          ))}

          {showAdd ? (
            <div className="space-y-1 mt-1">
              <Input
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="Template name..."
                className="h-8 text-xs"
              />
              <Input
                value={desc}
                onChange={(e) => setDesc(e.target.value)}
                placeholder="Task description..."
                className="h-8 text-xs"
              />
              <div className="flex gap-1">
                <Button onClick={handleCreate} size="sm" className="h-7 text-xs" disabled={!name.trim() || !desc.trim()}>
                  Save
                </Button>
                <Button onClick={() => setShowAdd(false)} variant="secondary" size="sm" className="h-7 text-xs">
                  Cancel
                </Button>
              </div>
            </div>
          ) : (
            <button
              onClick={() => setShowAdd(true)}
              className="text-xs text-muted-foreground hover:text-foreground transition-colors cursor-pointer flex items-center gap-1 mt-1"
            >
              <Plus className="w-3 h-3" />
              Add template
            </button>
          )}
        </div>
      )}
    </div>
  );
}
