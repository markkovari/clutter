import { useQuery } from "@tanstack/react-query";
import { api } from "@/api/client";

export function useAlerts() {
  const { data: alerts = [], isLoading } = useQuery({
    queryKey: ["alerts"],
    queryFn: api.alerts.list,
    refetchInterval: 30_000,
  });
  return { alerts, isLoading };
}

export function useStats() {
  const { data: stats, isLoading } = useQuery({
    queryKey: ["stats"],
    queryFn: api.stats.get,
    refetchInterval: 30_000,
  });
  return { stats, isLoading };
}

export function useCosts() {
  const { data: costs, isLoading } = useQuery({
    queryKey: ["costs"],
    queryFn: api.costs.get,
    refetchInterval: 60_000,
  });
  return { costs, isLoading };
}
