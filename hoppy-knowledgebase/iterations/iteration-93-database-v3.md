---
title: Iter-93 - hoppy db on the Database API v3
type: iteration
date: 2026-12-23
tags: [iteration, database, api-drift, scoped-api-keys]
status: completed
branch: iter-93/database-v3
---

# Iter-93 - hoppy db on the Database API v3

bunny removed v1 and v2 from the Database spec on 2026-12-01. Behaviour checked
live is in [[api/bunny-api-quirks]], the choices are in [[decision-log]].

## Tasks

- [x] v3 client and types in `database/`; what exists only in v1 moves to `database::v1`; v2 removed
- [x] `db list/get/create/update/delete`, `token`, `ping`, `statistics`, `usage`, `active-usage`, `live` and `config` on v3
- [x] `db v2`, `token generate-v2` and `token revoke-v2` removed
- [x] `db create --slug … --group …` keeps working through v1
- [x] `hoppy search` finds databases through v3
- [x] Problem details become a readable error; the scoped-key tip tells v1 from a missing permission
- [x] `db live` and `db group live` print IDs unchanged
- [x] `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --quiet`
- [x] Dogfood on the test account, everything deleted

## Acceptance criteria

- [x] A new live test creates, lists, updates, pings and deletes a database
- [x] A key with `Database.Read` can `get`; `db group` with it explains that v1 needs the account key

Left open: [[backlog/db-update-cannot-clear-replicas]].
