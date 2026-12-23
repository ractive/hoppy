---
title: db list --format json drops group_id
type: backlog
date: 2026-11-19
status: resolved
priority: low
origin: dogfooding-2026-11-19
resolved-in: iter-93
---

# `hoppy db list --format json` has no `group_id`

`hoppy 0.8.0 (9864633e706f+dirty 2026-10-27)`: `hoppy --format json db list`
returns, per database, only `current_size`, `group_name`, `id`, `name`, `url`
and `version`. The raw `GET /database/v1/databases` has `group_id` on every
entry, and `hoppy --format json db get <id>` shows it too.

Most groups in a real account have no name (`group_name` is `""` for every
group the dashboard or the Terraform provider created), so the list gives no
way to tell which group a database is in. bunny allows one database per group,
so that is the question the list is asked for: which groups are taken. The
table has the same gap (its "Group" column is the name, mostly empty).

Found while taking stock of an account before adding a database: three
databases, four groups, and no way to match them without one `db get` per
database.

## Fix sketch

Keep `group_id` in the list's model (it looks dropped on the way through the
serde struct) and print it in JSON. In the table, show the group's ID when its
name is empty.

## Resolution (iter-93)

Obsolete: the v3 API does not return the group. The URL still shows it: the
group ID is `group_` plus the 26 characters before the first `-` in the host name. New databases get a group of
their own, so "which groups are taken" no longer comes up when adding one.
