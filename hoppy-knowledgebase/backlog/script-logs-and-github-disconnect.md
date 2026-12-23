---
title: Edge Script logs and GitHub disconnect not covered
type: backlog
date: 2026-12-22
status: planned
priority: medium
origin: openapi-drift-2026-12-22
tags: [scripting, api-coverage]
---

# Edge Script logs, GitHub disconnect

- `GET https://scripting-logging.bunny.net/{scriptId}` and `/{scriptId}/{date}`: script logs, JSON or raw, filter by level, type and region. A separate host, so it needs its own base URL override
- `DELETE /compute/script/{id}/integration`
- `Integration` on script update, `Source` on releases

- [ ] `hoppy script logs`
- [ ] `hoppy script integration disconnect`

See [[research/openapi-drift-2026-12-22]].
