import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { DashboardLayout } from "@/layouts/dashboard-layout";

const queryClient = new QueryClient({
  defaultOptions: { queries: { refetchInterval: 15_000, retry: 1 } },
});

export default function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <DashboardLayout />
    </QueryClientProvider>
  );
}
