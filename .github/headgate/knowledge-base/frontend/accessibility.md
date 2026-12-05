# Accessibility Patterns

## ARIA for Interactive Components

### What to Flag
```tsx
// BAD -- clickable div with no role or keyboard support
<div onClick={handleClick}>Delete Invoice</div>

// GOOD -- use a Button from the design system (handles all of this)
<Button onClick={handleClick}>Delete Invoice</Button>

// If you must use a div (you shouldn't):
<div role="button" tabIndex={0} onClick={handleClick}
  onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") handleClick() }}>
  Delete Invoice
</div>
```

```tsx
// BAD -- icon-only button without accessible label
<Button onClick={onClose}><XIcon /></Button>

// GOOD
<Button onClick={onClose} aria-label="Close dialog"><XIcon /></Button>
```

```tsx
// BAD -- custom toggle without state announcement
<div className={active ? "bg-green-500" : "bg-gray-300"} onClick={toggle} />

// GOOD
<button role="switch" aria-checked={active} onClick={toggle}>
  Notifications
</button>
```

### What's Acceptable
- Design system components (e.g., Radix-backed primitives) handle ARIA internally -- no need to add redundant roles to `<Button>`, `<Dialog>`, `<Select>`
- Decorative elements (`aria-hidden="true"`) don't need labels

## Keyboard Navigation

### What to Flag
```tsx
// BAD -- mouse-only interaction
<div onMouseEnter={() => setOpen(true)} onMouseLeave={() => setOpen(false)}>
  <Tooltip>Payment details</Tooltip>
</div>

// BAD -- onClick on a non-focusable element without tabIndex
<span onClick={handleSelect}>Select account</span>

// BAD -- custom keyboard handling that breaks expected behavior
onKeyDown={(e) => {
  if (e.key === "Tab") {
    e.preventDefault()  // traps focus without implementing focus management
    doSomethingElse()
  }
}}
```

### What's Acceptable
- Hover-only enhancements that have keyboard alternatives (tooltip on hover + on focus)
- `tabIndex={-1}` for programmatically focused elements (error messages, headings after navigation)

## Focus Management for Modals/Dialogs

### What to Flag
```tsx
// BAD -- custom modal without focus trap
function Modal({ children, onClose }) {
  return (
    <div className="fixed inset-0 bg-black/50">
      <div className="bg-white p-4">{children}</div>
    </div>
  )
}
// Focus can escape behind the overlay. Esc doesn't close. No return focus.

// GOOD -- use design system Dialog (Radix handles focus trap, Esc, return focus)
<Dialog open={open} onOpenChange={setOpen}>
  <DialogContent>{children}</DialogContent>
</Dialog>
```

```tsx
// BAD -- focus not returned after closing a popover/dialog
const handleClose = () => {
  setOpen(false)
  // focus is now lost -- screen reader user is stranded
}

// GOOD -- Radix-based design system components handle this automatically
// If building custom: ref the trigger and focus it on close
const triggerRef = useRef<HTMLButtonElement>(null)
const handleClose = () => {
  setOpen(false)
  triggerRef.current?.focus()
}
```

### What's Acceptable
- Using design system `<Dialog>`, `<DropdownMenu>`, `<Select>` -- they handle focus management via Radix

## Semantic HTML

### What to Flag
```tsx
// BAD -- div soup for a data table
<div className="grid grid-cols-4">
  <div className="font-bold">Invoice</div>
  <div className="font-bold">Amount</div>
  {invoices.map(inv => (
    <>
      <div>{inv.number}</div>
      <div>{inv.amount}</div>
    </>
  ))}
</div>

// GOOD -- actual table with headers
<table>
  <thead>
    <tr><th scope="col">Invoice</th><th scope="col">Amount</th></tr>
  </thead>
  <tbody>
    {invoices.map(inv => (
      <tr key={inv.id}><td>{inv.number}</td><td>{inv.amount}</td></tr>
    ))}
  </tbody>
</table>
```

```tsx
// BAD -- heading hierarchy skipped
<h1>Dashboard</h1>
<h4>Recent Payments</h4>   {/* skipped h2, h3 */}

// GOOD
<h1>Dashboard</h1>
<h2>Recent Payments</h2>
```

### What's Acceptable
- Grid/flex layouts for non-tabular data (cards, dashboards)
- Using `<Text>` from the design system for styled text (it renders semantic elements)

## Financial Data for Screen Readers

### What to Flag
```tsx
// BAD -- screen reader announces "dash one comma two three four dot five six"
<span>-1,234.56</span>

// GOOD -- explicit label for amounts
<span aria-label="negative one thousand two hundred thirty-four dollars and fifty-six cents">
  -$1,234.56
</span>

// BAD -- status conveyed only by color
<span className={status === "overdue" ? "text-red-500" : "text-green-500"}>
  {amount}
</span>

// GOOD -- text label accompanies color
<span className={status === "overdue" ? "text-red-500" : "text-green-500"}>
  {amount} {status === "overdue" && <span>(Overdue)</span>}
</span>
```

```tsx
// BAD -- live region missing for async financial updates
// Balance updates silently, screen reader user doesn't know
<span>{balance}</span>

// GOOD -- announce balance changes
<span aria-live="polite" aria-atomic="true">{balance}</span>
```

### What's Acceptable
- Simple currency values in non-critical contexts without `aria-label` (e.g., a chart tooltip)
- Using `aria-live="polite"` rather than `"assertive"` for balance updates
