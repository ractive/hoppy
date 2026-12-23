---
title: Stream playlist and embed URLs and two library secret resets not covered
type: backlog
date: 2026-12-22
status: planned
priority: low
origin: openapi-drift-2026-12-22
tags: [stream, api-coverage]
---

# Stream additions

- `VideoModel.playlistUrl`; `VideoPlayDataModel.mp4FallbackUrls` and `embedUrl`
- `POST /videolibrary/{id}/resetWebhookSigningSecret`
- `POST /videolibrary/{id}/live/resetAutoCreateStreamKey`

- [ ] Show the URLs in `stream video get` and `stream video play`
- [ ] Add both reset commands

See [[research/openapi-drift-2026-12-22]].
