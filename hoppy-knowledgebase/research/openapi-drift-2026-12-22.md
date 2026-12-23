---
title: OpenAPI spec drift since October 2026, and how scoped API keys behave (2026-12-22)
type: research
date: 2026-12-22
status: completed
origin: fresh download of all published bunny.net OpenAPI specs, diffed structurally against specs/ (iter-87 snapshot, 2026-10-23), plus live checks with throwaway scoped keys
tags:
  - openapi
  - api-drift
  - scoped-api-keys
  - gap-analysis
---

# OpenAPI drift since October 2026, and scoped API keys

Follows [[research/openapi-drift-2026-10-23]]. bunny also publishes a dated
[changelog](https://bunny.net/docs/changelog.md), which is the quickest way to
see what is new; the spec diff is still needed for field-level changes.
`specs/` was refreshed in [[iterations/iteration-92-scoped-api-keys]].

## 1. Scoped API keys

Announced 2026-12-03. Same `AccessKey` header, prefix `bnyscpd_`, 53
characters today, alphabet includes `-` and `_`.

What the docs do not say, checked live on 2026-12-22:

| Area | Behaviour with a scoped key |
|---|---|
| `GET /storagezone/{id}` | `Password` is `null` without `StorageZone.Update`; `ReadOnlyPassword` is present with `.Read` |
| `GET /videolibrary/{id}` | `ApiKey` is `null` without `VideoLibrary.Update`; `ReadOnlyApiKey` is present with `.Read` |
| `GET /pullzone/{id}` | `ZoneSecurityKey` is withheld without `PullZone.Update` |
| Storage API (`storage.bunnycdn.com`) | 401: takes only zone passwords |
| Stream API (`video.bunnycdn.com`) | accepts the scoped key itself |
| Database v1 | 403 `You are not allowed to perform this action`, always |
| Database v2 and v3 | accepted |
| Shield | accepted with `Shield.*`, although the Shield spec does not mention scoped keys |
| CDN logging, origin errors | accepted (tested with a key holding every Read, Statistics and Logs permission) |
| `/search`, `/user`, `/apikey`, `/apikey/scoped` | 401 (per the docs, `/apikey/scoped` works with `GlobalAllow`; not tested) |
| Key limited to some resources | `get` by id works, every list call is 403 |
| Key used from an IP it does not allow | 403 `scopedApiKey.forbidden`, identical to a missing permission |

The 403 body comes in two spellings: `ErrorKey`/`Message` from some endpoints,
`errorKey`/`message` from others. A new library answers 404 on the Stream API
for a few seconds, whatever the key.

Key management is `/apikey/scoped` (list, get, create, copy, delete,
permissions). Keys cannot be edited.

## 2. Spec changes

| Spec | October | Now | Change |
|---|---|---|---|
| core-platform | 111 ops | 124 ops | scoped keys x6, pull zone tags x4, `GET /dnszone/resolve`, 2 library secret resets; storage zone FTP/SFTP switches; `PullZoneOriginType` 8 |
| database | 0.0.144, 34 ops | **1.0.3, 15 ops** | **v1 and v2 removed from the spec, v3 added** |
| magic-containers | 54 ops | 61 ops | logs search x3, exec, volume mounts, by-slug, statistics charts; `GET /apps/{appId}/statistics` deprecated |
| edge-scripting | 23 ops | 26 ops | script logs x2 (`scripting-logging.bunny.net`), GitHub disconnect |
| stream | 1.6.12 | 1.6.35 | `playlistUrl`, `mp4FallbackUrls`, `embedUrl`; no new ops |
| shield | 65 ops | 65 ops | `ruleConditionsLimit` |
| logging | | | `timezone` parameter on the v1 log download |
| partner-portal | 13 ops | 13 ops | integer to decimal on `UsageBreakdown.TotalUnits` |
| storage, origin-errors | | | byte-identical |

## 3. Impact on hoppy

Nothing in the diff breaks hoppy with the account key: database v1 and v2 still
answer live, and unknown enum values have been tolerated since iter-87.

Fixed in iter-92: `OriginType` 8 (`StreamLibrary`), `RegistryType` `oci`,
storage zone `FtpEnabled`/`SftpEnabled`/`ReadOnly`.

Left as features:

- [[backlog/db-api-v3-migration]] (the one with a deadline we do not know)
- [[backlog/container-app-logs-exec-and-charts]]
- [[backlog/container-new-fields-2026-12]]
- [[backlog/pull-zone-tags-and-dns-resolve]]
- [[backlog/script-logs-and-github-disconnect]]
- [[backlog/stream-new-fields-and-secret-resets-2026-12]]
- [[backlog/storage-commands-with-resource-limited-key]]
