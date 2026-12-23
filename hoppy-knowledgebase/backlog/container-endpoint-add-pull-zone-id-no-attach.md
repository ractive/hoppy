---
title: container endpoint add --pull-zone-id does not attach to the given pull zone
type: backlog
date: 2026-11-19
status: open
priority: medium
origin: dogfooding-2026-11-19
---

# `hoppy container endpoint add --pull-zone-id` reads as "attach", bunny creates a new zone anyway

Help text (`hoppy 0.8.0`): `--pull-zone-id <PULL_ZONE_ID>  Attach the endpoint
to an existing Pull Zone by ID (CDN only)`.

Not reproduced here (it needs a change in a live account); the evidence is
second-hand but consistent:

- one project's hosting notes (2026-08-31): the endpoint
  was added with `--pull-zone-id` of an existing zone, and bunny still created
  a new `mc-….b-cdn.net` zone for it. The existing zone had to be pointed at
  the endpoint with `POST /pullzone/<id>` and `{"OriginType": 5,
  "MagicContainersAppId": …, "MagicContainersEndpointId": …}`.
- The account today: that app's endpoint reports `pullZoneId` `<new zone id>`
  (`mc-….b-cdn.net`), while the zone that serves the site is `<existing zone id>`,
  with the same endpoint as its origin.

Another project's recovery runbook relies on the flag as documented
("CDN endpoint on the existing admin pull zone, so the hostname keeps
working"), so the wrong expectation is already written down in one place.

## Want

- A live check on the test account: add a CDN endpoint with `--pull-zone-id`
  of an existing zone, then compare the endpoint's `pullZoneId` with the one
  that was passed.
- If bunny ignores it: say so in the help text, or drop the flag, and point to
  what does work (`pull-zone update` setting the Magic Container origin, if
  hoppy can; otherwise the raw `POST /pullzone/<id>`).
