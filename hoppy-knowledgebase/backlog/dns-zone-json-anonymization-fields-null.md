---
title: dns zone get/list --format json shows the log anonymization fields as null
type: backlog
date: 2026-11-19
status: open
priority: low
origin: dogfooding-2026-11-19
---

# `hoppy dns zone get --format json`: `LoggingIPAnonymizationEnabled` and `LogAnonymizationType` are `null`

`hoppy 0.8.0 (9864633e706f+dirty 2026-10-27)`:

```sh
hoppy --format json dns zone get <zone id>
# … "LoggingEnabled": false, "LoggingIPAnonymizationEnabled": null, "LogAnonymizationType": null …
```

The raw `GET /dnszone/<zone id>` for the same zone:

```json
{ "LoggingEnabled": false, "LoggingIPAnonymizationEnabled": true, "LogAnonymizationType": 0 }
```

Same in `dns zone list --format json`, on all four zones of the account. The
keys are printed, so the fields are in the output model; the values do not
arrive (a name or type mismatch on the way in, probably:
`LogAnonymizationType` is a number in the API).

Why it matters: these two settings are what an OpenTofu import of a zone is
compared against (`log_anonymized`, `log_anonymized_style`). To know whether
adopting an existing zone would plan a change, the values had to be read with
curl.

## Fix sketch

Read both fields from the API response as they are (a `bool`, and a numeric
enum: `0` is what the Terraform provider calls `OneDigit`), and add a
regression fixture from a real zone.
