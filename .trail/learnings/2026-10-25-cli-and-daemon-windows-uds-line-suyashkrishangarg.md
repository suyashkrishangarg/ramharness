---
title: "CLI and daemon: Windows UDS, line writer, clap exit codes"
author: Suyashkrishangarg
date: 2026-10-25
branch: main
cost: { minutes: 90 }
id: l-c5728941
scope: repo
status: active
src: agent
touches:
  - ".github/workflows/engine.yml"
  - Memory.md
  - PROGRESS.md
  - Phases.md
  - README.md
  - engine/Cargo.lock
  - engine/Cargo.toml
  - engine/ENGINE_ALLOWLIST.md
  - engine/crates/ram-cli/Cargo.toml
  - engine/crates/ram-cli/src/main.rs
---

- `std::os::windows::net::UnixListener` is unstable on Rust 1.99, so `engine/crates/ram-server/src/transport.rs` uses blocking `uds_windows` on a `spawn_blocking` thread on Windows and `tokio::net::UnixListener` on Unix. Do not "simplify" the Windows branch to std.
- A `tokio::sync::Mutex` around the write half trips the workspace `await_holding_invalid_type` deny. `LineWriter` instead owns a task fed by `(line, oneshot ack)`; it writes, flushes, then acknowledges. That serializes whole lines and guarantees a response is on the wire before the request returns.
- clap must parse before `arg0_dispatch_or_else` (`try_parse` + `err.print()`), otherwise help/version cannot exit 0 and usage cannot exit 2 through the documented codes.
- Resume turn numbering must seed `turns_started` from the user messages in the seeded history (`engine/crates/ram-core/src/actor.rs`); starting at 0 makes a resumed session repeat `turn_index: 1`.
- `assert_cmd::Command::cargo_bin` is deprecated in 2.1; use `assert_cmd::cargo::cargo_bin_cmd!` / `cargo_bin!` in tests.
