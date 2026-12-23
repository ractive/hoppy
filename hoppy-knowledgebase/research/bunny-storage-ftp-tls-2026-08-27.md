---
title: Bunny Storage FTP — is it FTPS/encrypted?
type: research
date: 2026-08-27
status: completed
tags:
  - storage
  - ftp
  - security
  - research
---

# Bunny Storage FTP — is it FTPS/encrypted?

## Question

Is FTP upload to a bunny.net storage zone TLS-secured (FTPS)?

## Findings (live probe, 2026-08-27, `storage.bunnycdn.com`)

| Mode | Result |
|---|---|
| Plain FTP, port 21 | Accepted (`220 Service Ready.`, credentials in clear) |
| Explicit FTPS (`AUTH TLS` on 21) | **Works** — `234 Enabling TLS Connection`, TLS 1.3 `AEAD-AES256-GCM-SHA384`, valid Let's Encrypt cert `CN=storage.bunnycdn.com` (exp. 2026-11-15) |
| `AUTH SSL` | `504 Unrecognized AUTH mode` |
| `PBSZ 0` / `PROT P` (encrypted data channel) | `200 OK` both — data transfers can be encrypted |
| Implicit FTPS, port 990 | Connection refused |
| SFTP, port 22 | Port open (SFTP officially supported since 2022) |
| `FEAT` | Advertises only `UTF8` — TLS support is undocumented in FEAT |

## Official docs

- <https://bunny.net/docs/storage/ftp> says **"Encryption: Not supported"**, warns of MITM, recommends the HTTP API.
- SFTP announcement (<https://bunny.net/blog/introducing-edge-storage-sftp-support-s3-next/>) calls FTP "dated and insecure".

## Conclusion

Plain FTP is unencrypted and is what bunny documents. Explicit FTPS *does* work
in practice (undocumented, so unsupported — could disappear), and only if the
client is configured to require it (e.g. `curl --ftp-ssl-reqd`, FileZilla
"Require explicit FTP over TLS"). Default client behaviour ("use TLS if
available") is fine here but is downgrade-prone. For guaranteed encryption
use SFTP (port 22) or the HTTPS storage API (which `hoppy storage` uses).

## Related

- [[api/bunny-api-overview]]

## Tech sheet (verified 2026-08-27 with a throwaway zone)

| Capability | Value |
|---|---|
| Host / port | `storage.bunnycdn.com:21` (+ regional `<region>.storage.bunnycdn.com`) |
| Plain FTP | Yes (default; documented) |
| Explicit FTPS (`AUTH TLS`) | Yes — undocumented; `AUTH SSL` rejected |
| Implicit FTPS (990) | No |
| TLS versions | 1.3 (`AEAD-AES256-GCM-SHA384`), 1.2 (`ECDHE-ECDSA-AES256-GCM-SHA384`) |
| Certificate | Let's Encrypt, `CN=storage.bunnycdn.com`, verifies with system CAs |
| Data-channel encryption | `PBSZ 0` + `PROT P` accepted → encrypted `LIST`/transfers |
| Login | zone name / zone password (FTP password); home = `/<zone>/` |
| Transfer mode | `PASV` only; `EPSV` → `502`; active mode unreliable per docs |
| `SYST` | `UNIX Type: L8`; Unix-style `LIST` output |
| `FEAT` | Only `UTF8` advertised (TLS/SIZE/MDTM work but aren't listed) |
| `SIZE`, `MDTM` | Yes |
| `MLSD` | No (`502`) |
| `REST` (resume) | No — `502 Command REST not allowed by policy` |
| IPv6 | No AAAA record |
| SFTP alternative | Port 22 open, officially supported |
