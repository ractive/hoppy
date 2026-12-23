---
title: New Magic Containers fields not modeled (slug, GPU, rollback policy, HTTPS to container)
type: backlog
date: 2026-12-22
status: planned
priority: low
origin: openapi-drift-2026-12-22
tags: [containers, api-coverage]
---

# New Magic Containers fields

- `Application`: `slug`, `terminationGracePeriodSeconds`, `rollingUpdateFailurePolicy` (`rollback`/`complete`)
- create/patch: `gpu` (`type`, `count`), `rollingUpdateFailurePolicy`, `deploy`, `slug`
- endpoints: `containerUsesHttps`
- registries: `hostName` for the new `oci` type (hoppy reads `oci` since iter-92 but cannot create one)
- `GET /regions` and `/regions/optimal`: `gpuType`, `gpuCount` filters and `gpuTypes`
- image lookup: registry results, similar tags and images

- [ ] Read the fields in `container app get` and `container endpoint list`
- [ ] Add the create/update flags
- [ ] OCI registries, together with [[backlog/container-registry-bunny-registry]]

See [[research/openapi-drift-2026-12-22]].
