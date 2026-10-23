---
title: "C0.4 NIM preset: reasoning streams, stalls, and Windows script traps"
author: Suyashkrishangarg
date: 2026-10-23
branch: main
cost: { minutes: 45 }
id: l-b531a701
scope: repo
status: active
src: agent
touches:
  - Memory.md
  - PROGRESS.md
  - README.md
  - patches/README.md
  - scripts/load-env.ps1
  - scripts/cargo.ps1
---

NIM Super is a reasoning model: its Chat Completions stream fills `reasoning_content` first and commonly starts with `content: null`. With a tiny `max_tokens` it can spend the whole budget reasoning and return `finish_reason: "length"` with no answer. `scripts/nim-health.ps1` therefore asks for 1024 tokens and treats a 200 with a choice as healthy. The Chat wire still ignores reasoning deltas as text (ADR 0001 follow-up), but they arrive as stream activity and count as output tokens.

NIM can accept a request and then send no SSE bytes at all. Before the preset was bounded, one `codex exec` run waited on Codex's 5-minute idle timeout, retried, and stalled again ? about 10 minutes of silence. `create_nim_provider()` now sets `stream_max_retries = 2` and `stream_idle_timeout_ms = 60_000`; a later run hit the 60s timeout once and succeeded on the first reconnect. Keep the bound for this dev provider.

Two Windows script traps cost time. Dot-sourcing `scripts/load-env.ps1` defines `$root`, silently overwriting the caller's `$root`; use `$runRoot` in ad-hoc scripts. And `scripts/cargo.ps1` sets `$ErrorActionPreference = 'Stop'`, so `& scripts/cargo.ps1 ... *>&1 | Out-File $log` aborts on cargo's first stderr "Compiling" line with a false exit 1; wrap it as `cmd /c "powershell -NoProfile -File scripts\cargo.ps1 ... > log 2>&1"` or call `%USERPROFILE%\.cargo\bin\cargo.exe` directly.

`nim` is deliberately reserved, so `[model_providers.nim]` fails. A self-hosted NIM endpoint needs a different provider ID with `wire_api = "chat"`. NIM model IDs are also absent from Codex's model catalog, so runs log a fallback-metadata warning; that is expected until the C1 provider seam.
