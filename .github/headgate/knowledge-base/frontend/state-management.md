# State Management Patterns

## Server State vs Client State

Server state (data from the API) belongs in Apollo Client. Client state (UI toggles, form inputs, local preferences) belongs in Zustand or component state.

### What to Flag
```tsx
// BAD -- server data in useState, manually refetched
const [invoices, setInvoices] = useState<Invoice[]>([])
useEffect(() => {
  fetchInvoices().then(setInvoices)
}, [])

// GOOD -- Apollo manages cache, loading, errors, refetching
const { data, loading, error } = useQuery(GET_INVOICES)
```

```tsx
// BAD -- duplicating Apollo cache into Zustand
const setInvoices = useStore(s => s.setInvoices)
const { data } = useQuery(GET_INVOICES, {
  onCompleted: (d) => setInvoices(d.invoices)  // now there are two sources of truth
})

// GOOD -- read from Apollo, use Zustand only for UI state
const { data } = useQuery(GET_INVOICES)
const sortOrder = useStore(s => s.invoiceSortOrder)
const sorted = useMemo(() => sortBy(data?.invoices, sortOrder), [data, sortOrder])
```

### What's Acceptable
- Zustand for UI-only state: sidebar open/closed, selected tab, theme preference
- Zustand for cross-component coordination that doesn't involve server data
- `useState` for component-local UI state (dropdowns, toggles)

## Derived State Anti-Patterns

### What to Flag
```tsx
// BAD -- storing a computed value in state
const [items, setItems] = useState<Item[]>([])
const [filteredItems, setFilteredItems] = useState<Item[]>([])
const [searchQuery, setSearchQuery] = useState("")

useEffect(() => {
  setFilteredItems(items.filter(i => i.name.includes(searchQuery)))
}, [items, searchQuery])

// GOOD -- derive it
const filteredItems = items.filter(i => i.name.includes(searchQuery))
// If expensive, wrap in useMemo:
const filteredItems = useMemo(
  () => items.filter(i => i.name.includes(searchQuery)),
  [items, searchQuery]
)
```

```tsx
// BAD -- syncing props into state
function UserCard({ user }: { user: User }) {
  const [name, setName] = useState(user.name)
  useEffect(() => setName(user.name), [user.name])
  return <Text>{name}</Text>
}

// GOOD -- just use the prop
function UserCard({ user }: { user: User }) {
  return <Text>{user.name}</Text>
}
```

### What's Acceptable
- `useState` initialized from props when the component intentionally owns a local copy (e.g., form editing a draft)

## Form State with React Hook Form

### What to Flag
```tsx
// BAD -- manual form state management
const [email, setEmail] = useState("")
const [emailError, setEmailError] = useState("")
const validate = () => { if (!email.includes("@")) setEmailError("Invalid") }

// GOOD -- React Hook Form + Yup
const schema = yup.object({ email: yup.string().email().required() })
const { register, handleSubmit, formState: { errors } } = useForm({
  resolver: yupResolver(schema)
})
```

```tsx
// BAD -- validation schema doesn't match API contract
// API expects amount as integer cents, form validates as float dollars
const schema = yup.object({
  amount: yup.number().min(0.01).required()  // float dollars
})
// but submit sends: { amount: values.amount } without conversion
```

### What's Acceptable
- Simple single-field forms (search input) without React Hook Form
- `useState` for controlled inputs that don't need validation

## Cache Invalidation After Mutations

### What to Flag
```tsx
// BAD -- stale cache after mutation
const [createInvoice] = useMutation(CREATE_INVOICE)
await createInvoice({ variables: { input } })
// invoice list still shows old data

// GOOD -- refetch affected queries
const [createInvoice] = useMutation(CREATE_INVOICE, {
  refetchQueries: [{ query: GET_INVOICES }]
})

// ALSO GOOD -- update cache directly
const [createInvoice] = useMutation(CREATE_INVOICE, {
  update(cache, { data }) {
    cache.modify({
      fields: {
        invoices(existing = []) {
          const newRef = cache.writeFragment({ data: data.createInvoice, fragment: INVOICE_FRAGMENT })
          return [...existing, newRef]
        }
      }
    })
  }
})
```

### What's Acceptable
- Mutations that navigate away from the page (cache will be fresh on next visit)
- Using `refetchQueries` instead of manual cache updates -- correctness over performance

## Optimistic Updates

### What to Flag
```tsx
// BAD -- optimistic update without rollback on error
const [togglePaid] = useMutation(TOGGLE_PAID, {
  optimisticResponse: { togglePaid: { id, paid: true } }
  // no onError handler -- if mutation fails, UI stays in wrong state
})

// GOOD -- handle the failure
const [togglePaid] = useMutation(TOGGLE_PAID, {
  optimisticResponse: { togglePaid: { id, paid: true, __typename: "Invoice" } },
  onError: () => {
    toast.error("Failed to update payment status")
    // Apollo automatically rolls back optimistic response on error
  }
})
```

### What's Acceptable
- Skipping optimistic updates for non-interactive mutations (form submits that show a loading spinner)
- Apollo's built-in rollback handles cache revert -- no manual rollback needed
