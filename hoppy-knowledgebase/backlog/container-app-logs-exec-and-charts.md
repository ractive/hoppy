---
title: Container app log search, exec sessions and statistics charts not covered
type: backlog
date: 2026-12-22
status: planned
priority: medium
origin: openapi-drift-2026-12-22
tags: [containers, api-coverage]
---

# Container app logs, exec and charts

- `GET /apps/{appId}/logs` (filter by pod, container, region, text), `…/logs/labels`, `…/logs/labels/{labelId}`: would make `hoppy container logs` work without the syslog receiver and tunnel
- `POST /apps/{appId}/exec`: returns a URL and token for a shell session
- `GET /apps/{appId}/statistics/charts` replaces `GET /apps/{appId}/statistics`, which is now **deprecated** and is what `get_application_statistics` calls
- `PUT /apps/{appId}/volumes/{volumeId}/mounts`
- `GET /apps/by-slug/{slug}`

- [ ] Log search first: most value
- [ ] Move statistics to the charts endpoint
- [ ] Volume mounts, by-slug, exec

See [[research/openapi-drift-2026-12-22]].
