import { Card, CardContent, CardHeader, CardTitle } from "@clutter/ui";
import { useCosts } from "@/hooks/use-stats";

function formatCost(amount: number): string {
  return `$${amount.toFixed(2)}`;
}

export function CostPanel() {
  const { costs, isLoading } = useCosts();

  if (isLoading) {
    return <p className="text-muted-foreground text-sm py-4">Loading costs...</p>;
  }

  if (!costs) return null;

  return (
    <Card>
      <CardHeader>
        <CardTitle>Cost Tracking</CardTitle>
      </CardHeader>
      <CardContent>
        <div className="mb-4">
          <div className="text-3xl md:text-4xl font-bold text-primary">
            {formatCost(costs.total_estimated_cost)}
          </div>
          <div className="text-sm text-muted-foreground mt-1">Total estimated cost</div>
        </div>

        {costs.projects.length > 0 && (
          <div>
            <h3 className="text-xs uppercase tracking-widest text-muted-foreground mb-2 font-medium">
              Per Project
            </h3>
            <div className="space-y-2">
              {costs.projects.map((project) => (
                <div
                  key={project.project_id}
                  className="flex items-center justify-between py-1.5 border-b border-border last:border-0"
                >
                  <span className="text-sm font-medium truncate mr-3">
                    {project.project_name}
                  </span>
                  <span className="text-sm font-bold text-primary shrink-0">
                    {formatCost(project.estimated_cost)}
                  </span>
                </div>
              ))}
            </div>
          </div>
        )}
      </CardContent>
    </Card>
  );
}
