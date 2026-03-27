import { useState } from "react";
import { Plus } from "lucide-react";
import { Button, Input } from "@clutter/ui";

interface TaskFormProps {
  onSubmit: (description: string, repoUrl?: string) => void;
  isPending: boolean;
  error: string | null;
}

export function TaskForm({ onSubmit, isPending, error }: TaskFormProps) {
  const [desc, setDesc] = useState("");
  const [repo, setRepo] = useState("");

  function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    if (!desc.trim()) return;
    onSubmit(desc.trim(), repo.trim() || undefined);
    setDesc("");
    setRepo("");
  }

  return (
    <form onSubmit={handleSubmit} className="space-y-2 mb-4">
      <Input value={desc} onChange={(e) => setDesc(e.target.value)} placeholder="Task description..." />
      <Input value={repo} onChange={(e) => setRepo(e.target.value)} placeholder="Repo URL (optional)" />
      <Button type="submit" className="w-full" disabled={isPending || !desc.trim()}>
        <Plus className="w-4 h-4 mr-2" />
        Add Task
      </Button>
      {error && <p className="text-destructive text-sm">{error}</p>}
    </form>
  );
}
