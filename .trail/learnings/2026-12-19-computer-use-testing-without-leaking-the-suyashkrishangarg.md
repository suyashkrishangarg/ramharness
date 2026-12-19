---
title: "Computer use: testing without leaking the screen"
author: Suyashkrishangarg
date: 2026-12-19
branch: main
id: l-6fa6a23e
scope: repo
status: active
src: agent
---

## Decided
- Never send a real screenshot of the owner's desktop to a cloud model, and never click or type on the real desktop in tests: the owner's editor is open. The real-desktop tests are `#[ignore]` and only capture locally and move the mouse and back. Live model checks run under `--permission-mode read-only` with no terminal attached, so the `computer` call is denied before any capture. That still proves the provider accepts the schema.
- Computer calls are policy class `Browser`, not `Exec`. Exec is trust-gated and its handling assumes a sandbox; Browser asks in read-only and workspace-write modes, and the desktop is never sandboxed.
- The process is not made DPI aware. Capture (GetSystemMetrics with BitBlt) and SetCursorPos then use the same logical pixels, so clicks land where the model saw them. Setting DPI awareness process-wide would change other code's coordinates.

## Watch out
- A CLI rebuild after adding a crate to ram-server took about 10 minutes. Build before starting other cargo commands.
