# Memory — cross-session handoff

**Purpose:** what the next session needs that the code and `PROGRESS.md` do not
say by themselves. `PROGRESS.md` stays the live status file; this file holds
working knowledge, gotchas and in-flight state. Append at the end of a session;
do not duplicate checkpoint status here beyond a pointer.

**Last updated:** 24 October 2026 (C0.3).

## Where things stand

- Phase 0, checkpoint C0.3 — Chat Completions wire path restored in the pinned
  Codex fork. See `PROGRESS.md` §7 and `docs/adr/0001-chat-completions-wire.md`.
- Fork base: `f970f4be6783428af0d39527102917a5305c71d7` in `vendor/codex`
  (gitignored). Fork edits are delivered as `patches/0001-c0.3-chat-completions.patch`
  plus the ADR; the `engine/` copy happens at C1.1.
- Next: C0.4 — NIM provider and tool call, after the owner says go.

## How to resume a session

1. Read `PROGRESS.md`, then the current checkpoint in `Phases.md`, then the
   relevant `Rules.md` boundaries.
2. `trail status`; use `trail ask` before broad grep once nodes exist.
3. Check `vendor/codex` is at the pinned commit and carries the applied fork
   patches: `git -C vendor/codex status` should show the C0.3 changes. If it is
   clean, re-apply `patches/0001-c0.3-chat-completions.patch`. Never commit
   `vendor/codex` itself.
4. Re-read this file's "Gotchas" before running builds.

## Gotchas learned the hard way

- `scripts/cargo.ps1` drops single-dash flags. `-p codex-cli` silently becomes a
  whole-workspace build (pulls GStreamer/V8). Always use `--package`. A dropped
  flag once turned `cargo clean -p cached` into a full clean.
- Cargo writes progress to stderr. Merge with `*>&1 | Out-File $log` and read
  `$LASTEXITCODE`; a direct `2>&1` pipe can report exit 1 on success.
- `codex-core` tests need `RUST_MIN_STACK=33554432` on Windows; two
  `agent::control` tests overflow the default test stack.
- Two core tests cannot pass on this machine without extra setup:
  `agents_md_paths_preserve_symlinked_cwd` needs Developer Mode (os error 1314),
  and the two `code_mode_host` gRPC tests need `codex-code-mode-host.exe`, whose
  V8 v152.2.0 prebuilt binding URL returns HTTP 404 (only `V8_FROM_SOURCE=1`
  works). Both are known environment failures, not regressions.
- Smart App Control blocked freshly built binaries (os error 4551); it is off
  now. If a new binary is blocked again, check the CodeIntegrity log first.
- Responses and Chat mock servers must send a content-bearing "added"/first
  event before deltas; debug Codex panics with `OutputTextDelta without active
  item` otherwise.
- `ResponseEvent` has no `PartialEq`; test assertions must match variants.
  `ResponseItem` does implement `PartialEq`.
- `JsonSchema::default()` serializes to `{}` — an empty tool schema is `{}`, not
  `{"type":"object","properties":{}}`.
- The command tool in this fork is `exec_command`, not `shell`; `apply_patch` is
  a freeform (custom) tool.
- Config schema fixture is generated: `just write-config-schema` (i.e.
  `cargo run -p codex-config-schema --bin codex-write-config-schema`). The
  `config_schema_matches_fixture` test fails until it is regenerated.

## Working agreements

- Owner says "go" per checkpoint; do not start the next one early.
- Do not mark a checkpoint done without tests and evidence in `PROGRESS.md`.
- NIM is development-only; the key lives in `.env.local` and never appears in
  logs, commits or `config.toml`.
- Fork changes: ADR + `PROGRESS.md` entry + patch, every time.
- No UI, TUI, desktop, web or IDE work until engine GA.

## Useful locations

- Fork source: `vendor/codex/codex-rs`
- Chat wire types: `codex-api/src/chat.rs`
- Chat SSE parser: `codex-api/src/sse/chat.rs`
- Chat endpoint: `codex-api/src/endpoint/chat.rs`
- Prompt→messages mapping: `core/src/chat_completions.rs`
- Wire dispatch: `core/src/client.rs` (`ModelClientSession::stream`)
- Test scaffolding (temp, not committed):
  `%TEMP%\opencode\c03_mock_chat.py`, `c03_run_chat_headless.ps1`
