---
title: "Session worktrees: Windows handles and losing the turn's steps"
author: Suyashkrishangarg
date: 2026-12-19
branch: main
id: l-653329b8
scope: repo
status: active
src: agent
touches:
  - engine/crates/ram-server/src/worktree.rs
  - engine/crates/ram-sandbox/tests/mxc.rs
---

- Removing a worktree while the agent built for it is still alive fails on Windows. `git worktree remove --force` empties the folder and unregisters it, then fails with "Permission denied" on the folder itself, because the old agent holds open handles. The removal is therefore deferred until `Relocating` has swapped in the fresh agent and dropped the old one. A mutation that removes first makes the test fail.
- A move must carry the turn's steps to the fresh agent. Without them, a live Gemini Flash Lite run lost track after the second move and made worktrees by hand with `git worktree add`. The steps are rebuilt from the turn's events with `TranscriptBuilder::apply_event`.
- A tool that moves the session runs alone in its step; other calls in that step answer "Not run".
- The MXC sandbox's PATH has no System32. `ping` and `powershell` are "not recognized" in a sandboxed `cmd`, so the run finishes at once. Call PowerShell by its full path for a delay in tests.
