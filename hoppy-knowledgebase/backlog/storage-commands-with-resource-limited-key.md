---
title: hoppy storage cannot find the password with a key limited to selected zones
type: backlog
date: 2026-12-22
status: planned
priority: medium
origin: openapi-drift-2026-12-22
tags: [storage, scoped-api-keys]
---

# `hoppy storage` with a resource-limited scoped key

`storage ls/upload/download/rm` take a zone **name** and look the password up
through `GET /storagezone?search=`. A scoped key limited to selected zones may
not list, so the lookup fails with a 403 even though the key could read the
zone by id. This is the most useful CI key there is (one zone, nothing else).
Workaround: set `BUNNY_STORAGE_KEY`.

- [ ] Accept `--zone-id` and fetch the zone by id, no list call

Related: [[backlog/storage-upload-key-lookup-per-file-no-retry]].

See [[research/openapi-drift-2026-12-22]].
