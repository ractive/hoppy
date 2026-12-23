---
title: db update cannot remove the last replica region
type: backlog
date: 2026-12-23
status: open
priority: low
origin: iteration-93-database-v3
tags: [database]
---

# `db update` cannot remove the last replica region

`--replicas-region` replaces the list, and leaving it out keeps the list, so
there is no way to go back to no replicas. The API takes `"ReplicasRegions": []`
(checked live 2026-12-23). `db group update` has the same gap.

- [ ] Add `--no-replicas`, in conflict with `--replicas-region`
