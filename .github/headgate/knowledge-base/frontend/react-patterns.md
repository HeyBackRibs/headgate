# React Patterns

## Server vs Client Component Boundaries

### Push "use client" to the Leaves
```tsx
// BAD -- entire page is now client-rendered
"use client"

export default function InvoicesPage() {
  const [filter, setFilter] = useState("")
  return (
    <div>
      <Header />           {/* didn't need to be client */}
      <InvoiceTable />     {/* didn't need to be client */}
      <FilterInput value={filter} onChange={setFilter} />
    </div>
  )
}

// GOOD -- only the interactive bit is client
export default function InvoicesPage() {
  return (
    <div>
      <Header />
      <InvoiceTable />
      <FilterInput />      {/* this one has "use client" */}
    </div>
  )
}
```

### What to Flag
- `"use client"` at the route/page level when only a small subtree needs interactivity
- Data fetching with `useQuery`/`useEffect` for data that's available at request time (should be a Server Component)
- Missing `loading.tsx` or `<Suspense fallback>` on routes that fetch data

### What's Acceptable
- `"use client"` on leaf components that use hooks, event handlers, or browser APIs
- `"use client"` on components that depend on Zustand or Apollo's `useQuery`

## Error Boundaries

### What to Flag
```tsx
// BAD -- no error boundary on a data-fetching route
// If the query fails, the whole app crashes
export default function PaymentsPage() {
  return <Suspense fallback={<Skeleton />}><PaymentsList /></Suspense>
}

// GOOD -- error.tsx exists alongside page.tsx, or explicit ErrorBoundary
export default function PaymentsPage() {
  return (
    <ErrorBoundary fallback={<PaymentError />}>
      <Suspense fallback={<Skeleton />}><PaymentsList /></Suspense>
    </ErrorBoundary>
  )
}
```

### What's Acceptable
- Simple presentational pages with no async data don't need error boundaries

## useEffect Pitfalls

### What to Flag
```tsx
// BAD -- derived state in useEffect
const [items, setItems] = useState<Item[]>([])
const [total, setTotal] = useState(0)
useEffect(() => {
  setTotal(items.reduce((sum, i) => sum + i.amount, 0))
}, [items])

// GOOD -- compute it directly
const total = items.reduce((sum, i) => sum + i.amount, 0)

// BAD -- fetching in useEffect without cleanup
useEffect(() => {
  fetch(`/api/invoices/${id}`).then(r => r.json()).then(setData)
}, [id])

// GOOD -- use Apollo useQuery or at minimum handle cleanup
const { data, loading, error } = useQuery(GET_INVOICE, { variables: { id } })
```

### What's Acceptable
- `useEffect` for genuine side effects: event listeners, subscriptions, DOM measurement
- `useEffect` with proper cleanup function for subscriptions

## Key Prop Misuse

### What to Flag
```tsx
// BAD -- array index as key on a reorderable/filterable list
{invoices.map((inv, i) => <InvoiceRow key={i} invoice={inv} />)}

// GOOD -- stable unique identifier
{invoices.map((inv) => <InvoiceRow key={inv.id} invoice={inv} />)}
```

### What's Acceptable
- Index keys on static lists that never reorder (e.g., a fixed nav menu)

## Memoization

### What to Flag
```tsx
// BAD -- useMemo on a trivial computation
const label = useMemo(() => `${user.firstName} ${user.lastName}`, [user])

// BAD -- useCallback on a handler passed to a plain HTML element
const onClick = useCallback(() => setOpen(true), [])
return <button onClick={onClick}>Open</button>

// BAD -- React.memo on a component that receives new objects every render
const Row = React.memo(({ style }: { style: object }) => <div style={style} />)
// parent: <Row style={{ color: "red" }} />  -- new object each render, memo is useless
```

### What's Acceptable
- `useMemo` for expensive computations (filtering/sorting large lists)
- `useCallback` for functions passed to memoized child components
- `React.memo` on components confirmed to re-render unnecessarily via profiler
- `useMemo` to stabilize object/array references passed to dependency arrays
