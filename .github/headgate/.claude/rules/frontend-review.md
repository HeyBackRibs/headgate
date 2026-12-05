---
globs:
  - "**/*.ts"
  - "**/*.tsx"
  - "**/*.jsx"
  - "**/*.js"
---

# Frontend Review Checklist

Use this file for React/Next.js-specific checks. Common voice, severity,
verdict, submission, reconciliation, and budget rules live in
`constitution.md`, `severity.md`, `review-protocol.md`,
`voice-and-tone.md`, and `budget-management.md`.

## Complexity Assessment

- Simple: under 200 changed lines and no sensitive paths. Focus on 1-2 material findings.
- Complex: over 200 changed lines, auth/payment/billing/middleware paths, routing changes, or new dependencies. Run the full checklist.

## Frontend Impact Safety

Before approving a frontend PR, map whether the diff changes contracts that
other files or tests depend on:

| Change | Required check | Why it matters |
| --- | --- | --- |
| Removed or renamed exported component, hook, prop, route, feature flag, testid, GraphQL operation, or fragment | Grep for consumers before approving. | Callers, tests, routes, or generated GraphQL references can break outside the diff. |
| Added or changed route, layout, page, redirect, middleware, or query-param behavior | Check loading, error, empty, unauthorized, and navigation states. | User-facing flows often fail in non-happy-path states. |
| Server/client boundary changed | Check hydration safety, browser-only APIs, and data fetched before render. | Hydration mismatches and client-only assumptions break production pages. |
| Apollo/GraphQL query or mutation changed | Check variables, cache updates, optimistic responses, refetches, and error handling. | UI can show stale financial data or success before the backend accepted the operation. |
| Form or action state changed | Check disabled, pending, retry, validation, and double-submit behavior. | Ambiguous UI state can trigger duplicate or incorrect financial actions. |

## Design System

| Check | Rule | Why it matters |
| --- | --- | --- |
| Raw controls/text where design system components exist | `FRN-001` | UI drifts from the design system. |
| Inline styles where Tailwind/design tokens exist | `FRN-004` | Styling becomes inconsistent and harder to change. |
| Raw hex colors instead of tokens | maintainability | Color changes require manual search. |

## Server and Client Components

| Check | Rule |
| --- | --- |
| Unnecessary `"use client"` | `FRN-003` |
| Client boundary placed at route top instead of leaf | `FRN-003` |
| Client-side data fetching that can run server-side | performance |
| Missing `loading.tsx` or `error.tsx` for routes that fetch or fail | reliability |

## State and Performance

| Check | Why it matters |
| --- | --- |
| Server state held only in `useState` | No caching, revalidation, or dedupe. |
| Derived state stored separately | State can desync from source values. |
| Array index as key for reorderable items | React can attach state to the wrong row. |
| Hydration-sensitive values rendered differently on server and client | Page can flicker, warn, or render stale values after hydration. |
| Raw `<img>` where `next/image` is appropriate | Loses responsive sizing and lazy loading. |
| Sequential fetch waterfall | User waits for avoidable round trips. |

## Financial UI and Security

| Check | Rule |
| --- | --- |
| `new Date()` used for receipt, transaction, or payment dates | `BIZ-002` |
| UI and downloadable document format the same financial date differently | data-integrity |
| Success toast shown before mutation success is verified | correctness |
| `dangerouslySetInnerHTML` without sanitization | `SEC-004` |
| Client-side secrets or API keys | `SEC-002` |
| Client-only validation for critical operations | `SEC-003` |

## Code Hygiene

| Check | Rule |
| --- | --- |
| `console.log` in production path | `FRN-002` |
| Commented-out code | maintainability |
| Debug bypass flag | security |
| `any` without a concrete reason | maintainability |

## UX Behavior Scope

HeadGate reviews code correctness, security, and patterns. It does not validate
visual design quality or user-flow intent. For frontend PRs that change UX
behavior and otherwise pass, include this sentence in the verdict body:

> Note: This review covers code correctness, security, and patterns. UX behavior should be validated by a human reviewer or QA.

Do not block solely on UX judgment. Do block when a UX state creates a
correctness or safety bug: false success, missing error state, stale financial
display, duplicate-submit path, unreachable required action, or broken
authorization/navigation state.

## Skip

- ESLint, Prettier, and TypeScript compiler errors.
- Generic design preferences without a correctness, security, or pattern issue.
