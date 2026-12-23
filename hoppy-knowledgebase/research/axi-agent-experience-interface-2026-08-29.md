---
title: AXI (Agent eXperience Interface) — what it teaches, gap analysis for hoppy
type: research
date: 2026-08-29
status: active
tags: [research, cli, llm, agent, output-format, ux]
source: https://axi.md/
resource: https://github.com/kunchenguid/axi
description: Ten AXI principles for agent-facing CLIs mapped against the current hoppy 0.7.0 surface, with ranked improvements
recommendation: Fix JSON-mode hints, exit-code taxonomy, non-TTY prompts, totals in table/text, and ship a SKILL.md before considering TOON
related:
  - "[[cli/help-text-style]]"
  - "[[cli/command-tree]]"
  - "[[research/cli-design-patterns]]"
  - "[[backlog/drill-down-hints]]"
---

# AXI — Agent eXperience Interface

Source: <https://axi.md/> and `.agents/skills/axi/SKILL.md` in the repo. Author: Kun Chen.
Claim: 10 design principles for CLIs consumed by AI agents; self-published benchmarks
(915 runs, GitHub + browser tasks) show AXI-style CLIs beating both raw CLIs and MCP on
success rate and cost (mostly through fewer turns and far fewer input tokens than MCP
schema overhead).

## The ten principles (condensed)

| # | Principle | Concrete rule |
|---|-----------|---------------|
| 1 | Token-efficient output | TOON format on stdout (`items[N]{a,b,c}:` header + CSV-ish rows), ~40% fewer tokens than JSON |
| 2 | Minimal default schemas | 3–4 fields per list row; `--fields` to request more; long bodies only in detail views |
| 3 | Content truncation | Truncate at 500–1500 chars with `... (truncated, N chars total)` + `--full` escape hatch |
| 4 | Pre-computed aggregates | `count: 30 of 847 total`, `checks: 3/3 passed` — cheap derived fields that save a round trip |
| 5 | Definitive empty states | `tasks: 0 closed tasks found in this repository` — never silent empty output |
| 6 | Structured errors & exit codes | 0 success (incl. no-op), 1 error, 2 usage; idempotent mutations (`already closed (no-op)` → 0); `error:`/`help:` lines listing valid flags; no interactive prompts; progress on stderr only |
| 7 | Ambient context | Opt-in `mytool setup` installs a SessionStart hook (Claude Code / Codex / OpenCode) that injects a compact dashboard; secondary: installable `SKILL.md` |
| 8 | Content first | Bare invocation prints live data + `bin:` path + one-line description, not usage |
| 9 | Contextual disclosure | `help[N]:` lines after lists/mutations with 2–3 parameterized next commands (`<id>`), omitted on self-contained output |
| 10 | Consistent help | Every subcommand: `--help` with flags, defaults, 2–3 examples, subcommand-scoped only; `-V` fast path |

## Critical take on AXI itself

- Benchmarks are the author's own, on two reference tools; the gains come mainly from
  fewer turns (combined operations, aggregates, hints), not from TOON. Treat TOON as the
  least-proven principle — it is a niche format with no ecosystem tooling (`jq` etc.).
- "Content first" (principle 8) is written for local tools. For hoppy every no-arg
  invocation would be an authenticated API call — slow, surprising, and a paging risk.
  Not worth adopting literally.
- Errors-on-stdout (principle 6) conflicts with POSIX convention and with hoppy's
  disciplined stdout/stderr split. The real requirement is *structured* errors with a
  code and a hint; the channel is secondary.

## Gap analysis vs hoppy 0.7.0

Evidence from three code audits (2026-08-29). File refs are in `crates/hoppy-cli/src/`.

| # | Principle | hoppy today | Verdict |
|---|-----------|-------------|---------|
| 1 | Token-efficient | `json` / `table` / `text`; default `table` even when piped (no TTY detection in output path, `cli.rs:141`). `text` is headerless TSV. | Partial — `text` is compact but lossy |
| 2 | Minimal schemas | Table rows are hand-curated 2–7 columns (good). JSON dumps full API objects. **No `--fields`**. | Partial |
| 3 | Truncation | `TABLE_CELL_MAX=60` used at only 4 call sites (`output.rs:231`); script code silently cut at 80 chars with no size hint (`script.rs:122`). **No `--full`**; hint points at `--format json`. | Weak |
| 4 | Aggregates | `TotalItems`/`HasMoreItems` in JSON envelope only; table/text show no totals except `db v2 list` (`database.rs:598`). | Weak |
| 5 | Empty states | table → `No results.` on **stderr**; `text` → **zero bytes**; JSON → `[]`. Never resource-specific. | Weak |
| 6 | Errors / exit codes | Every runtime failure is exit 1 (`main.rs:330-337`); usage = 2 via clap (undocumented). JSON error is `{"error":{"message"}}` with no `code`/`status`/`hint` although `ApiError` has them (`core/types.rs:1188`). 33 hand-rolled stdin confirmations, **no TTY check**: in a pipe they read EOF → "Aborted." → **exit 0** silent no-op. No `--if-exists`; no retry/backoff on 429/5xx; no HTTP timeout on clients. | **Worst gap** |
| 7 | Ambient context | Completions + man pages shipped. No `SKILL.md`, `AGENTS.md`, `llms.txt`, hook, or `hoppy setup`. `cli/command-tree.md` is hand-maintained and stale since iter-23. | Missing |
| 8 | Content first | Bare `hoppy` → help on stderr, exit 2. | Missing (deliberately skip live-data variant; but print help to stdout / exit 0 is cheap) |
| 9 | Next-step hints | `hints::tip` exists (19 call sites / ~329 subcommands) but is **disabled under `--format json`** (`main.rs:44-46`) and goes to stderr. | Present, but off in the agent path |
| 10 | Consistent help | `--help` everywhere, every flag has help (enforced by test). But `after_help` examples on 2/329 commands; 10 global flags re-rendered in every subcommand help (~60–70% boilerplate). `help-text-style.md` checklist is 0/8. | Weak |

Naming: verb conventions in `decision-log.md:120` are violated in >10 groups (`add`/`delete`
pairs, `upsert`, `set-thumbnail`, `autoscaling-get`, `mint`/`revoke-v2`...). `--id` alias
only landed on `list` subcommands, so `endpoint list --id` vs `endpoint delete --app-id`.
No name→id resolution anywhere.

## Recommended improvements (ranked by agent impact / cost)

1. **Non-TTY confirmations must fail, not no-op.** If stdin is not a terminal and `--yes`
   is absent: `error: refusing to prompt (stdin is not a TTY); pass --yes`, exit 1. Also
   make "Aborted." exit non-zero. Centralize the 33 prompt sites into one helper.
2. **Exit-code taxonomy.** 0 ok/no-op, 1 runtime, 2 usage, then dedicated codes for auth
   (3), not-found (4), rate-limit (5), etc. Document in `docs/MANUAL.md`. `fixture_refresh.rs`
   already has the pattern.
3. **Structured errors.** JSON: `{"error":{"code","status","message","hint"}}`; text:
   `error: …` + `hint: …`. Data is already on `ApiError`. Add generic hints for 401/403/404/429.
4. **Stop suppressing hints under `--format json`** — drop the format clause in
   `main.rs:44-46`, keep hints on stderr (survives `| jq`; agent shells capture both
   streams). Do *not* put hints in the JSON envelope: it breaks `jq '.[]'` and gets
   stripped by any filter. Expand coverage to modules with zero hints.
   Observation (2026-08-29): agents in practice often prefer `table`/`text` and use JSON
   only with a `jq` filter, so table/text quality (items 5–6) is the agent path.
5. **Totals and empty states everywhere.** Table/text footer `N of M total (more pages)`
   on stderr; resource-specific empty message (`No pull zones found.`) — and emit it in
   `text` mode too, never zero bytes. Merge `--all` pages into one table.
6. **`--fields` and `--full`.** Global `--fields a,b,c` for list/get in all formats;
   `--full` to lift truncation; truncate with size hint (`… (truncated, N chars)`) by
   default for script code, log bodies, descriptions.
7. **Ship agent context.** Generate `SKILL.md` + `llms.txt`-style compact command tree
   from clap at build time (xtask, like man pages) and expose `hoppy docs [--command X]`.
   Retire hand-maintained `command-tree.md`. Optional `hoppy setup --claude-code`
   installing a SessionStart hook is lower priority.
8. **Help hygiene.** Hide global flags from subcommand help (`hide = true` + a
   `hoppy help globals` section), add `after_help` examples systematically (the
   `help-text-style.md` template), `See also:` cross-refs.
9. **Idempotent mutations + resilience.** `--if-exists` / `--if-not-exists` (or make
   delete-404 a no-op with exit 0 and a message), retry with backoff on 429/5xx,
   request timeouts on all reqwest clients.
10. **Naming.** Finish the `--id` alias on non-`list` subcommands; audit verb drift
    against `decision-log.md:120`.
11. **TTY-aware default format** (json/tsv when stdout is not a terminal). Cheap, but a
    behaviour change for scripts — decide explicitly.
12. **TOON**: not recommended now. Revisit only if a `--format toon` is trivially added on
    top of the same serde path and token cost is measured on real hoppy outputs.

## Open questions

- Errors: stay on stderr (POSIX), but "structured" should mean *line-oriented*
  (`error: …` + `hint: …`, AXI's own format), not a JSON blob. stderr already
  carries hints/progress, so `JSON.parse(stderr)` can never be a contract; the
  machine signals are the exit code and greppable `error:`/`hint:` prefixes.
  Keep the `--format json` stderr envelope single-line if it stays at all.
- `text` format has no header row; add `--headers` (or headers by default) so agents
  can map TSV columns without guessing.
