---
title: hoppy logs origin-errors takes MM-DD-YYYY while logs pull-zone takes RFC 3339
type: backlog
date: 2026-11-16
status: planned
priority: low
origin: dogfooding-2026-11-16
---

# `logs origin-errors --date` and `logs pull-zone --from` take different date formats

`hoppy logs pull-zone --id <zone id> --from 2026-11-16T22:10:00Z` takes
RFC 3339, but `hoppy logs origin-errors --id <zone id> --date 2026-11-16`
fails with `invalid date "2026-11-16": expected MM-DD-YYYY (e.g.
10-29-2025)`. The API's path wants MM-DD-YYYY, but the CLI could accept
ISO `YYYY-MM-DD` (and RFC 3339) and convert, so both log commands take
the same dates. At least the error could show the ISO date converted
("did you mean 11-16-2026?").

Also worth checking and noting in `logs origin-errors --help` what the
log lists: an origin's 403 apparently does not count as an error. On
2026-11-16 every pull got a 403 for ten minutes and the origin-error
log for the day was empty; `logs pull-zone` showed them.
