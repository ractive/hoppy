---
title: Database API v1 and v2 are gone from the spec; move hoppy db to v3
type: backlog
date: 2026-12-22
status: resolved
priority: high
origin: openapi-drift-2026-12-22
tags: [database, api-drift, scoped-api-keys]
resolved-in: iter-93
---

# Move `hoppy db` to the Database API v3

The Database API went public on 2026-12-01 as v3, and the published spec no
longer has v1 or v2. Both still answer live (2026-12-22), but bunny announced
no end date. hoppy uses only v1 and v2, and v1 rejects scoped API keys.

What differs in v3:

- PascalCase fields, `Items`/`CurrentPage`/`TotalItems`/`HasMoreItems` paging, `perPage` instead of `per_page`
- `PUT …/auth/generate` and `POST …/auth/revoke`, as in v2
- **No replacement for groups, fork, restore or list_versions**

- [x] `db fork`, `db restore`, `db versions` and `db group …` stay on v1 until it stops
- [x] Add v3 to `crates/bunny-net-api/src/database/`
- [x] Make plain `hoppy db list/get/create/delete` use v3 and drop the `db v2` level (breaking JSON output)
- [x] `hoppy search` looks up databases through v1 today; move it too

See [[research/openapi-drift-2026-12-22]].
