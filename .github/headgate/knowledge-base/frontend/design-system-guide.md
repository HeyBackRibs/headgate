# Design System Component Mapping

Raw HTML controls and unstyled text elements are a frequent source of frontend review round-trips. Prefer your project's design system components instead of raw HTML equivalents when a design system is configured.

## Component Mapping

| Raw HTML | Design System Component | Notes |
|----------|-------------------------|-------|
| `<button>` | `<Button>` | All interactive buttons |
| `<span>`, `<p>`, `<h1>`...`<h6>` | `<Text>` / typography primitives | Styled text rendering |
| `<input>` | `<Input>` | Form inputs |
| `<select>` | `<Select>` | Dropdowns |
| Custom toast/notification | `<Toast>` | All notifications |
| Custom alert/banner | `<Alert>` | All alert messages |
| Custom dropdown | `<DropdownMenu>` | All dropdown menus |
| Custom modal/dialog | `<Dialog>` | All modals |

## Review Rule

When a project defines a design system (configured via `.headgate.yml` or repo knowledge), flag raw HTML elements that bypass available design system primitives. This is `FRN-001`, a constitution **Layer 2** rule — a **MEDIUM** finding posted as a `COMMENT` (non-merge-blocking) per `severity.md`, not a HIGH/REQUEST_CHANGES blocker. Still flag it; just don't block the merge on it alone. It matters because:
- Design system inconsistency affects user experience and accessibility
- Raw elements don't inherit theme tokens (dark mode, spacing, typography)
- Maintenance burden -- changes to the design system don't propagate

## Exceptions

Raw HTML is acceptable for:
- `<div>` and `<section>` for layout (no design system primitive needed)
- `<form>` for form containers
- `<img>` should use `next/image` (or framework image primitive) when applicable
- Custom components that wrap design system primitives
