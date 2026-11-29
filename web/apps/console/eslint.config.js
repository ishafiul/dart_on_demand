//  @ts-check

import { tanstackConfig } from "@tanstack/eslint-config"
import { plugin as shadcn } from "@shadcn/lint"

// The design system's rules: apps build pages from @workspace/ui components
// and theme tokens. They may place a component (layout classes), but not
// restyle it, and never use raw colors, arbitrary values or inline styles.
// Change the look in packages/ui instead, so every app stays consistent.
const designSystem = {
  files: ["src/**/*.{ts,tsx}"],
  plugins: { shadcn },
  settings: { shadcn: { ui: "@workspace/ui/components" } },
  rules: {
    "shadcn/no-restyle": ["error", { allow: ["layout"] }],
    "shadcn/no-raw-colors": "error",
    "shadcn/no-arbitrary-values": "error",
    "shadcn/no-inline-styles": "error",
    "shadcn/no-unknown-classes": "error",
    "shadcn/require-static-classes": "error",
  },
}

export default [
  ...tanstackConfig,
  {
    rules: {
      "import/no-cycle": "off",
      "import/order": "off",
      "import/consistent-type-specifier-style": "off",
      "sort-imports": "off",
      "@typescript-eslint/array-type": "off",
      "@typescript-eslint/require-await": "off",
      "pnpm/json-enforce-catalog": "off",
    },
  },
  designSystem,
  {
    ignores: ["eslint.config.js", ".prettierrc", "src/routeTree.gen.ts", ".output/**", ".tanstack/**", ".cloudflare/**", "cloudflare.config.ts"],
  },
]
