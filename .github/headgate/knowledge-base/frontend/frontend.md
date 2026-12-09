# Frontend React & Next.js Patterns
- **Server/Client & State (`FRN-001`..`FRN-004`)**: Default to Server Components; push `"use client"` to leaves; use design system components and Tailwind tokens over raw HTML/inline styles/hex colors; remove `console.log` and avoid unguarded `any`.
- **State & Rendering**: Keep server state in query/cache layers rather than mirroring in `useState` or duplicating derived state; never use array indices as keys for reorderable lists; keep SSR/CSR hydration output identical; avoid sequential fetch waterfalls.
- **Financial UI & Forms (`BIZ-002`, `SEC-003`, `SEC-004`)**: Format currency minor units via `Intl.NumberFormat`; use server/PSP timestamps; wait for confirmed mutation success before showing success toasts; disable duplicate submits while in flight.
- **Accessibility**: Interactive elements need semantic roles/buttons, keyboard handlers, focus trapping on modals, and accessible labels/error announcements.
