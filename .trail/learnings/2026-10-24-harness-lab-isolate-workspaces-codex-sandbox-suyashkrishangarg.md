---
title: "Harness Lab: isolate workspaces, Codex sandbox reality, per-protocol SSE"
author: Suyashkrishangarg
date: 2026-10-24
branch: main
id: l-2d5f7701
scope: repo
status: active
src: agent
---

The Harness Lab runs agents on fixtures, and three failures shaped the runner.

Agent workspaces must live outside this repository. A fixture nested under
`harness/.runs/` made Claude Code walk parent directories, find this repo's
`AGENTS.md` and git root, and write `hello.txt` at the repo root instead of in
the fixture. `runner.rs` now copies each fixture to
`%TEMP%\ramharness-lab\<run-id>\workspace` and runs `git init` there, which gives
Claude Code a project boundary inside the workspace.

`codex exec` has no approval channel, so `workspace-write` classifies ordinary
commands as needing approval and policy rejects them with "approval policy is
Never ... blocked by policy". The Lab therefore defaults Codex runs to
`danger-full-access` and records `sandbox`/`unsandboxed` in every summary;
`--sandboxed` exists for experiments only. This is Lab plumbing and must not be
copied into the engine, where approvals and audit are C1 work.

The gateway has to match each client's streaming dialect: Claude Code requires
Anthropic SSE `event:` lines in addition to `data:` lines, while Responses
clients only read `data:`. Hosted tools such as `web_search` cannot be mapped
to Chat Completions, so the translator drops them with a warning instead of
failing the request.
