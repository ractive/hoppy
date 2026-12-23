---
title: container template env takes a secret only as an argument, and --add can fail between two writes
type: backlog
date: 2026-11-19
status: open
tags:
  - container
  - env
  - secrets
---

# `container template env --add NAME=value`: the value is in the process list, and one call in eight failed

hoppy 0.8.0 (9864633e706f+dirty 2026-10-27), macOS. Seen while setting sixteen variables on a
new Magic Containers app, one call per variable.

## 1. A secret can only be given as an argument

```sh
hoppy container template env --app-id <app> --container-id <container> --add "BETTER_AUTH_SECRET=$VAL"
```

There is no way to hand the value over on standard input or from a file. A database token or a
session secret is therefore readable in the machine's process list (`ps`) for as long as the call
runs, and ends up in shell history when typed.

**Wanted:** `--add-stdin NAME` (the value is read from standard input, no trailing newline added),
or `--add NAME=@path`, or `--env-file`. One of them is enough.

## 2. `--add` failed twice out of sixteen calls; a second try worked

The calls ran one after the other, a few hundred milliseconds apart, right after
`container app create` and `container app region-settings-update`. The app's status was
`progressing` at the time (bunny had begun to start it).

- Call 1 (`NODE_ENV=production`) and call 13 (`MCP_DYNAMIC_REGISTRATION=true`) ended with a
  non-zero exit status. The same two calls, repeated a minute later, succeeded.
- **Not known:** the error text. The script sent standard error to `/dev/null`, so this report
  cannot say whether it was a 409, a 5xx or a time-out. Not reproduced since.
- `--list` afterwards showed exactly the variables whose call had succeeded, so nothing was
  half-written.

`--add` reads the template, adds one variable and writes the template back. If bunny answers a
write with a conflict while the app is being deployed, a retry inside hoppy (two or three tries
with a short wait) would hide it; if the failure is something else, at least the status code
belongs in the message.

**Wanted:** find out what the API answers when a template is updated while the app is
`progressing`, and retry what is safe to retry. A `--add` that takes several `NAME=value` pairs in
one read-modify-write would also cut sixteen writes to one.

### A third time, on `--remove`

Later the same day: `--remove MIGRATE_ON_BOOT` ended with exit status 1 and the variable was
still listed; the same call two minutes later removed it. Both times the app was `progressing`
(the first time a new pod was failing to start after a `deploy`). The error text was again not
kept (standard error went to `/dev/null`), so the status code is still unknown. Three failures in
about twenty writes, all while the app was not `active`.
