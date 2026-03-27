import { cn } from "@/lib/utils";
import { cva, type VariantProps } from "class-variance-authority";

const badgeVariants = cva(
  "inline-flex items-center rounded-md px-2.5 py-1 text-xs font-bold transition-colors",
  {
    variants: {
      variant: {
        default: "bg-muted text-muted-foreground",
        open: "bg-muted text-muted-foreground",
        claimed: "bg-blue-950/60 text-primary",
        in_progress: "bg-amber-950/60 text-warning",
        done: "bg-green-950/60 text-success",
        failed: "bg-red-950/60 text-destructive",
        success: "bg-green-950/60 text-success",
        started: "bg-blue-950/60 text-primary",
        waiting: "bg-amber-950/60 text-warning",
        idle: "bg-muted text-muted-foreground",
      },
    },
    defaultVariants: {
      variant: "default",
    },
  }
);

export interface BadgeProps
  extends React.HTMLAttributes<HTMLSpanElement>,
    VariantProps<typeof badgeVariants> {}

export function Badge({ className, variant, ...props }: BadgeProps) {
  return <span className={cn(badgeVariants({ variant }), className)} {...props} />;
}

export function StatusBadge({ status }: { status: string }) {
  const variant = (["open", "claimed", "in_progress", "done", "failed", "success", "started", "waiting", "idle"].includes(status)
    ? status
    : "default") as BadgeProps["variant"];
  return <Badge variant={variant}>{status.replace("_", " ")}</Badge>;
}
