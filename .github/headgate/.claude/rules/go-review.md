---
globs: ["**/*.go"]
---
# Go Review Checklist
Map impact radius from changed signatures -> targeted caller grep -> tests. Skip gofmt/golangci-lint items and style noise.
- **Financial & Domain (all Go PRs):** `BIZ-001` silent coercion; `BIZ-002` client financial timestamps; `BIZ-003` unlogged post-payment discards; `FIN-001` float money (ratios/rates exempt); `FIN-002` money lacking currency; `FIN-003` in-place UPDATE on append-only ledger; `FIN-004` unlocked balance write (`SELECT ... FOR UPDATE`/serializable/optimistic version); `SEC-007` missing tenant/org scoping; `SEC-003` auth after guard.
- **Architecture & Errors:** `ARC-001` domain importing infra; `ARC-002` logic in handlers/consumers; `ARC-003` domain coupled to ORM/proto/HTTP; `DAT-003` cross-aggregate tx without saga; `PAT-003` producer interfaces; `COR-001` swallowed errors; `PAT-001` unwrapped errors; `PAT-002` string-matched errors/enums.
- **Resources, SQL & Tests:** `COR-003` missing `Close()`; `COR-004` unbounded goroutines; `PAT-004` missing `context.Context`; `COR-002` data races/escaped mutex pointers; `SEC-001` SQL concat; `rows.Err()` outside loop; nullable sort order; `TST-001`/`TST-002`/`TST-003` tests & failure cases.
