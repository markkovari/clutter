import { useState } from "react";
import { Button, Input, Card, CardContent } from "@clutter/ui";

interface ProjectFormProps {
  onSubmit: (name: string, repoUrl: string, description?: string) => void;
  onCancel: () => void;
  isPending: boolean;
  error: string | null;
}

export function ProjectForm({ onSubmit, onCancel, isPending, error }: ProjectFormProps) {
  const [name, setName] = useState("");
  const [repoUrl, setRepoUrl] = useState("");
  const [description, setDescription] = useState("");

  return (
    <Card className="mb-4">
      <CardContent className="p-4 space-y-2">
        <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="Project name" />
        <Input value={repoUrl} onChange={(e) => setRepoUrl(e.target.value)} placeholder="Repository URL" />
        <Input value={description} onChange={(e) => setDescription(e.target.value)} placeholder="Description (optional)" />
        <Button
          onClick={() => onSubmit(name.trim(), repoUrl.trim(), description.trim() || undefined)}
          disabled={!name.trim() || !repoUrl.trim() || isPending}
          className="w-full"
        >
          Create Project
        </Button>
        <Button onClick={onCancel} variant="secondary" className="w-full">
          Cancel
        </Button>
        {error && <p className="text-destructive text-sm">{error}</p>}
      </CardContent>
    </Card>
  );
}
