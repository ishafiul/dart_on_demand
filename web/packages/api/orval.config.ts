// Generates the typed client from openapi.json (the deploy API's document;
// refresh it with `pnpm gen`, which runs `api openapi` and then Orval).
import { defineConfig } from "orval"

export default defineConfig({
  // TanStack Query hooks (useListApps, useDeploy, ...) over fetch.
  api: {
    input: { target: "./openapi.json" },
    output: {
      mode: "tags",
      target: "./src/gen/endpoints",
      // Models as zod schemas (types inferred from them), so responses can
      // be checked at runtime against the same definitions.
      schemas: { path: "./src/gen/model", type: "zod" },
      client: "react-query",
      httpClient: "fetch",
      clean: true,
      override: {
        mutator: { path: "./src/fetcher.ts", name: "apiFetch" },
        // GETs: useQuery + useSuspenseQuery; writes: useMutation.
        query: { useSuspenseQuery: true, signal: true },
        // Every response is parsed with its zod schema in apiFetch: data
        // that doesn't match the API's document is an error, not a lie.
        // Calls return the success body itself (errors throw ApiError).
        fetch: {
          runtimeValidation: true,
          includeHttpResponseReturnType: false,
        },
        includeSchemaInArguments: true,
      },
    },
  },
})
