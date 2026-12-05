# Financial UI Patterns

## Currency Formatting

### What to Flag
```tsx
// BAD -- manual string concatenation
<span>${amount.toFixed(2)}</span>
<span>{`$${(amount / 100).toFixed(2)}`}</span>
<span>{"USD " + amount}</span>

// GOOD -- Intl.NumberFormat with explicit currency
const formatted = new Intl.NumberFormat("en-US", {
  style: "currency",
  currency: currencyCode,  // "USD", "MXN", etc. -- never hardcoded
}).format(amountInCents / 100)

// GOOD -- reusable formatter
function formatCurrency(amountCents: number, currency: string): string {
  return new Intl.NumberFormat("en-US", {
    style: "currency",
    currency,
  }).format(amountCents / 100)
}
```

```tsx
// BAD -- hardcoded "$" assumes USD
<Text>${invoice.amount}</Text>

// GOOD -- currency comes from the data
<Text>{formatCurrency(invoice.amountCents, invoice.currency)}</Text>
```

```tsx
// BAD -- floating point arithmetic on currency
const total = items.reduce((sum, i) => sum + i.price, 0)  // 0.1 + 0.2 = 0.30000000000000004

// GOOD -- work in integer cents, format only for display
const totalCents = items.reduce((sum, i) => sum + i.priceCents, 0)
<Text>{formatCurrency(totalCents, currency)}</Text>
```

### What's Acceptable
- Hardcoded locale in `Intl.NumberFormat` if the app is single-locale
- Helper functions that wrap `Intl.NumberFormat` with app-specific defaults

## Decimal Precision

### What to Flag
```tsx
// BAD -- toFixed can round financial amounts silently
const display = (amount / 100).toFixed(2)  // toFixed rounds: 1005/100 = 10.05, but 1005n might not

// BAD -- displaying raw cents to the user
<Text>{transaction.amountCents}</Text>  // user sees "12345" instead of "$123.45"

// BAD -- mixing cents and dollars in the same view
<Text>Total: ${totalDollars}</Text>
<Text>Fee: {feeCents}c</Text>
```

### What's Acceptable
- `Intl.NumberFormat` handles rounding correctly for currency display
- Integer cents throughout the data layer, formatted only at the display boundary

## Timezone Handling

### What to Flag
```tsx
// BAD -- client-side Date for financial timestamps. BIZ-002.
const receiptDate = new Date().toLocaleDateString()

// BAD -- displaying server timestamp without timezone consideration
<Text>{transaction.createdAt}</Text>  // raw ISO string shown to user

// BAD -- formatting in client timezone without indicating which timezone
<Text>{new Date(transaction.createdAt).toLocaleString()}</Text>
// user in EST sees different time than user in PST for the same transaction

// GOOD -- explicit timezone, using server-provided timestamp
<Text>
  {new Intl.DateTimeFormat("en-US", {
    dateStyle: "medium",
    timeStyle: "short",
    timeZone: "America/Los_Angeles",  // or user's configured timezone
  }).format(new Date(transaction.createdAt))}
</Text>
```

```tsx
// BAD -- date mismatch between UI and exported documents
// Screen shows "Mar 15" (user's local time) but PDF receipt says "Mar 14" (UTC)
```

### What's Acceptable
- Using the server timestamp as the source of truth, formatted with explicit timezone
- Relative timestamps ("2 hours ago") for non-financial display (activity feeds)
- Omitting timezone indicator for date-only displays where the date comes from the server

## Mutation Result Verification

### What to Flag
```tsx
// BAD -- success toast before checking the result
const [submitPayment] = useMutation(SUBMIT_PAYMENT)
const handleSubmit = async () => {
  await submitPayment({ variables: { input } })
  toast.success("Payment submitted!")  // what if the mutation returned an error in data?
}

// GOOD -- check the response
const handleSubmit = async () => {
  const { data, errors } = await submitPayment({ variables: { input } })
  if (errors || !data?.submitPayment?.success) {
    toast.error(data?.submitPayment?.message ?? "Payment failed")
    return
  }
  toast.success("Payment submitted!")
}
```

```tsx
// BAD -- no error handling on financial mutation
const [refundPayment] = useMutation(REFUND_PAYMENT, {
  onCompleted: () => toast.success("Refund processed!"),
  // no onError -- user gets no feedback if it fails
})

// GOOD
const [refundPayment] = useMutation(REFUND_PAYMENT, {
  onCompleted: (data) => {
    if (data.refundPayment.success) {
      toast.success("Refund processed!")
    } else {
      toast.error(data.refundPayment.message)
    }
  },
  onError: (err) => toast.error(`Refund failed: ${err.message}`),
})
```

### What's Acceptable
- Non-financial mutations (update profile, toggle setting) with simpler error handling
- GraphQL errors caught at the Apollo Link level for generic error toasts

## Loading and Error States for Financial Operations

### What to Flag
```tsx
// BAD -- no loading state on payment button (user double-clicks)
<Button onClick={handlePay}>Pay Now</Button>

// GOOD -- disabled while in flight
<Button onClick={handlePay} disabled={loading}>
  {loading ? "Processing..." : "Pay Now"}
</Button>
```

```tsx
// BAD -- financial data displayed without handling loading/error
const { data } = useQuery(GET_BALANCE)
return <Text>Balance: {formatCurrency(data.balance, "USD")}</Text>
// crashes if data is undefined, shows stale data on error

// GOOD
const { data, loading, error } = useQuery(GET_BALANCE)
if (loading) return <Skeleton />
if (error) return <Alert variant="error">Unable to load balance</Alert>
return <Text>Balance: {formatCurrency(data.balance.amountCents, data.balance.currency)}</Text>
```

```tsx
// BAD -- retry logic without idempotency awareness
const handlePay = async () => {
  try {
    await submitPayment()
  } catch {
    // auto-retry could double-charge
    await submitPayment()
  }
}

// GOOD -- show error, let user decide
const handlePay = async () => {
  try {
    await submitPayment({ variables: { idempotencyKey } })
  } catch (err) {
    toast.error("Payment failed. Please try again.")
  }
}
```

### What's Acceptable
- Skeleton loaders for non-financial data
- Automatic retries for read-only queries (Apollo's default retry policy)
- Simplified loading states for non-destructive operations
