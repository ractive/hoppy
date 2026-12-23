---
title: storage upload resolves the zone's key per file, and one failed lookup fails the upload
type: backlog
date: 2026-11-19
status: open
priority: medium
origin: dogfooding-2026-11-19
---

# `hoppy storage upload --zone <name>` looks the zone up on every call and does not retry

`hoppy 0.8.0 (9864633e706f+dirty 2026-10-27)`. Uploading a static site of 88
files to a new storage zone with one `hoppy --quiet storage upload --zone
my-site --remote-path <f> --file <f>` per file (the loop a deploy
by hand uses), 3 of the 88 calls failed with:

```text
Error: fetching storage zones to resolve access key: HTTP request failed:
error sending request for url
(https://api.bunny.net/storagezone?page=1&perPage=1000&search=my-site): client error
```

The files themselves were fine: each of the three went through on the next
try. A `hoppy pull-zone purge <id>` a minute later failed once the same way
(`tcp connect error: Operation timed out`) and worked on the second try. So
the cause is a flaky moment of `api.bunny.net`, and what makes it hurt is
hoppy's side:

- Every upload by zone name first asks the core API for the zone's password.
  88 files are 88 lookups of the same value, each a chance to fail, and each a
  request against the account API's rate limit.
- A lookup (or a purge) that fails on connect is not tried again; the command
  exits non-zero at once. In a loop without its own retry the site ends up
  with missing files and no summary of which.

## Fix sketch

- Retry idempotent requests (the GET lookup, the PUT of a file, the purge) a
  few times with a short backoff on connect errors and timeouts.
- For many files: an `upload` that takes a directory (`--dir out/` with an
  optional `--delete` for what is gone), resolving the key once. Until then,
  say in `storage upload --help` that `--reveal-env`/a storage password in the
  environment skips the lookup, if it does.
