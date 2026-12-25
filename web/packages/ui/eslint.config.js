//  @ts-check

import { tanstackConfig } from "@tanstack/eslint-config"
import { plugin as shadcn } from "@shadcn/lint"

// This package is the design system: its components define the styles, so
// they may restyle and use the theme's arbitrary values. Raw colors and
// unknown classes are still errors: everything comes from the theme tokens
// in src/styles/globals.css.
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
      // shadcn writes `import * as React` for types; `shadcn add` keeps
      // regenerating it, so components keep their upstream form.
      "@typescript-eslint/consistent-type-imports": "off",
    },
  },
  {
    files: ["src/**/*.{ts,tsx}"],
    plugins: { shadcn },
    rules: {
      "shadcn/no-raw-colors": "error",
      "shadcn/no-inline-styles": "error",
      "shadcn/no-unknown-classes": "error",
      "shadcn/require-static-classes": "error",
    },
  },
  // Also upstream's form: checks its types say aren't needed.
  {
    files: ["src/components/**/*.tsx"],
    rules: {
      "@typescript-eslint/no-unnecessary-condition": "off",
      "@typescript-eslint/no-unnecessary-type-assertion": "off",
    },
  },
  // Chart colors are data: they come from each chart's config.
  {
    files: ["src/components/chart.tsx"],
    rules: { "shadcn/no-inline-styles": "off", "no-shadow": "off" },
  },
  {
    ignores: ["eslint.config.js", ".prettierrc"],
  },
]
