import { Skeleton } from "@workspace/ui/components/skeleton"

import { ApiErrorAlert } from "@/components/api-error"

/** What a page shows while its data loads, and if that fails. */
export const routeStates = {
  pendingComponent: () => <Skeleton className="h-48 w-full" />,
  errorComponent: ({ error }: { error: unknown }) => <ApiErrorAlert error={error} />,
}
