---
title: CI cargo test hid failures behind the first failing binary
author: Suyashkrishangarg
date: 2026-12-21
branch: main
id: l-b3d9c4f4
scope: repo
status: active
src: agent
touches:
  - ".github/workflows/engine.yml"
  - engine/crates/ram-tools/src/edit.rs
  - engine/crates/ram-tools/src/path.rs
  - engine/crates/ram-tools/src/shell.rs
---

cargo test stops at the first test binary that fails, so on Linux CI the ram-sandbox recovery failure hid three ram-tools lib tests that had always assumed Windows (a backslash path, cmd.exe being present, and an edit through a symlink that skipped the resolve step the real tool does). They only showed once ram-sandbox went green. The big test steps in engine.yml now pass --no-fail-fast so every failure shows in one run. Tests that use Windows paths or shells must branch on cfg!(windows). Locally, WSL here has no pkg-config or libssl-dev, so a full Linux run needs CI or those packages.
