---
title: BUNNY_DATABASE_URL in the environment silently becomes the database API base
type: backlog
date: 2026-11-19
status: open
priority: medium
origin: dogfooding-2026-11-19
---

# `hoppy db …` breaks when `BUNNY_DATABASE_URL` is set

`hoppy 0.8.0 (9864633e706f+dirty 2026-10-27)`:

```sh
BUNNY_DATABASE_URL=libsql://example.invalid hoppy db list
# Error: HTTP request failed: builder error for url (libsql://example.invalid/v1/databases): URL scheme is not allowed
```

hoppy takes `BUNNY_DATABASE_URL` as the base URL of bunny's database API. The
variable is not in `hoppy --help` or `hoppy db --help` (only `BUNNY_API_KEY`
is), and its name is the obvious one for an application's own libSQL address:
one project's app reads exactly that variable, and its runbook has to say
"unset BUNNY_DATABASE_URL before running hoppy db". Anyone who sources an
app's `.env.local` to get `BUNNY_API_KEY` runs into it, and the error names
neither the variable nor the fix.

## Fix sketch

- Rename the override to something that cannot collide
  (`HOPPY_DATABASE_API_URL`, in line with `HOPPY_RECORD_DIR` and
  `HOPPY_NO_REDACT`), and document it where the other API base overrides are.
- If the old name must keep working: ignore a value whose scheme is not
  `http`/`https`, and say in the error which variable the URL came from.
