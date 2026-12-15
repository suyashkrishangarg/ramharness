---
title: "C1.1: clippy closure lints fork crates too; dev-deps are per-crate"
author: Suyashkrishangarg
date: 2026-10-24
branch: main
id: l-0ddb058d
scope: repo
status: active
src: agent
touches:
  - engine/app-server/src/message_processor.rs
---

Running 'cargo clippy -p ram-protocol ... -p ramharness-cli --all-targets -- -D warnings' (the CI selector) also lints every fork crate in the compile closure, because workspace [lints] are inherited by workspace members: before the selection went green we had to fix a clippy::let_and_return in engine/app-server/src/message_processor.rs and a clippy::redundant_clone in a ram-runtime test. Also: 'cargo test' compiles [dev-dependencies] eagerly, so a crate whose tests use pretty_assertions must declare it in its own [dev-dependencies] even when 'cargo check' passes without it (E0432 otherwise). CI runs fmt --check too, which fails on any edited file rustfmt would reformat, fork crates included.
