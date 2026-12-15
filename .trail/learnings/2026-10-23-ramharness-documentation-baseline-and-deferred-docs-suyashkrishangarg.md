---
title: ramharness documentation baseline and deferred docs
author: Suyashkrishangarg
date: 2026-10-23
branch: main
id: l-355e6c9f
scope: repo
status: active
src: agent
touches:
  - Phases.md
  - PROGRESS.md
  - README.md
  - AGENTS.md
---

Phases.md v1.1 is the single checkpoint plan: 62 checkpoints across Phases 0-8, each with goal, tasks, acceptance criteria and artifacts. PROGRESS.md is the only live status file. Design.md is intentionally deferred to Phase 9 because no UI is built before engine GA. Memory.md is intentionally deferred to C0.3, the first source-code checkpoint, so there is no second tracker to drift. Trail has 0 nodes because the repo is docs-only until the Codex fork lands in engine/; this is expected, not a failure. Start every session with PROGRESS.md, the current checkpoint in Phases.md, and the relevant Rules.md boundaries. The NIM key stays in .env.local and is never committed.
