---
globs: ["**/*.ts", "**/*.tsx", "**/*.jsx", "**/*.js"]
---
# Frontend Review Checklist
Grep consumers whenever exported components, hooks, props, routes, feature flags, `testid`s, or GraphQL ops change. Check loading/error/empty/unauthorized states, SSR/CSR hydration, Apollo cache/refetch/optimistic updates, and form double-submit/pending states.
- **Design System & React:** `FRN-001` design system components over raw HTML; `FRN-004` Tailwind/tokens over inline styles/raw hex; `FRN-003` push `"use client"` to leaves & Server Components default; no server state mirrored in `useState`, no derived state copies, no array-index keys on reorderable lists, avoid fetch waterfalls.
- **Financial UI, Security & Hygiene:** `BIZ-002` server/PSP financial timestamps; consistent UI/export dates; toast only after mutation confirms; `SEC-004` `dangerouslySetInnerHTML`; `SEC-002` client secrets; `SEC-003` client-only auth; `FRN-002` no `console.log`. Skip ESLint/Prettier/TS compiler noise.
- **UX Scope Note (for UX-changing passing frontend PRs):** `> Note: This review covers code correctness, security, and patterns. UX behavior should be validated by a human reviewer or QA.` Block on safety/state bugs only.
