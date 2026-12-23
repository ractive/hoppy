---
title: Pull zone tags and DNS zone lookup by domain not covered
type: backlog
date: 2026-12-22
status: planned
priority: medium
origin: openapi-drift-2026-12-22
tags: [pull-zone, dns, api-coverage]
---

# Pull zone tags, DNS zone by domain

- `GET/POST/DELETE /pullzone/{id}/tags`, `GET /pullzone/tags?key=&value=`: key/value tags
- `GET /dnszone/resolve?domain=`: zone id for a domain, without listing zones

A tag is `{"Key": …, "Value": …}`, and the recorder and `--debug` redact any
field named exactly `Key`: the tag client needs an exception or its fixtures
will lose the tag names.

- [ ] `hoppy pull-zone tag list/add/remove` and `pull-zone list --tag`
- [ ] `hoppy dns zone get --domain`

See [[research/openapi-drift-2026-12-22]].
