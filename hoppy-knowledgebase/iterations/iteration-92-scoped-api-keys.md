---
title: Iter-92 - scoped API keys, December API drift, dependency updates
type: iteration
date: 2026-12-22
tags: [iteration, scoped-api-keys, security, api-drift, dependencies]
status: completed
branch: iter-92/scoped-api-keys
---

# Iter-92 - scoped API keys, December API drift, dependency updates

bunny.net released scoped API keys on 2026-12-03. Findings, live behaviour and
the spec diff: [[research/openapi-drift-2026-12-22]].

## Tasks

### Keep scoped keys out of recordings
- [x] `recording/redact.rs` redacts any value containing `bnyscpd_`, wherever it appears; `--debug` uses the same rule
- [x] The leak audit in `fixture-refresh` had its own copy of the 72-character check and the same gap; it now calls the redactor's function
- [x] `secret_scan` test fails when a file in the repository contains a bunny key other than the known fakes

### Work with a scoped key in `BUNNY_API_KEY`
- [x] Resources parse when bunny sends `null` for a withheld secret
- [x] `ApiError` reads camelCase bodies (the 403 used to print as an empty error)
- [x] `auth check` succeeds without `Billing.Read`
- [x] `stream` commands send the scoped key straight to the Stream API
- [x] `stream video upload --resumable` resolves the library key before it creates the video
- [x] `storage ls`/`download` use the read-only password when the full one is withheld
- [x] 401/403 errors get a tip that explains the scoped-key cause

### Manage scoped keys
- [x] `hoppy apikey scoped list/get/permissions/create/copy/delete`
- [x] `create` requires an expiry decision and a `--resource` for each permission; it never widens to all resources by itself

### Drift and dependencies
- [x] Refresh `specs/`; file feature gaps in the backlog
- [x] `OriginType` 8, `RegistryType` `oci`, storage zone FTP/SFTP switches (`--ftp-enabled`, `--sftp-enabled`)
- [x] `cargo update`, `walkdir` 3; `cargo deny check` passes; CI actions already current

### Gates and dogfooding
- [x] `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --quiet`
- [x] Dogfood on the test account with real scoped keys, all resources deleted

## Acceptance criteria
- [x] A key created by hoppy never appears in `--record` or `--debug` output
- [x] `storage-zone get`, `stream library get` and `stream video list` work with a read-only scoped key
- [x] Review findings fixed (6 of 6): copies of full-access keys, tips for other credentials, permissions that grant nothing
- [x] `live-api` suite run on the test account
