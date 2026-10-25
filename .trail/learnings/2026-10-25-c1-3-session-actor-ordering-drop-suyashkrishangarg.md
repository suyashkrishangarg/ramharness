---
title: "C1.3 session actor: ordering, drop order and feature unification gotchas"
author: Suyashkrishangarg
date: 2026-10-25
branch: main
id: l-b0eee369
scope: repo
status: active
src: agent
---

C1.3 session actor (engine/crates/ram-core): one OS thread + current-thread Tokio runtime per session owns the only SessionLog writer. Five things that cost a debugging cycle:

1. `tokio::select!` is behind the `macros` feature. ram-core's dev-dependencies enabled it for tests, so `cargo test` passed while `cargo build` failed with E0433. Feature unification across dev/normal deps hides this; always run `cargo build` too.

2. A `biased;` select can see the provider's completion oneshot resolve while item events still sit in the per-turn mpsc. The golden session failed on exactly this (turn.completed before item.delta). Drain `turn.events.try_recv()` in `close_turn` before writing any terminal turn.* event, for completion, cancel, timeout, shutdown and drop.

3. `SessionHandle::drop` must cancel the root token and join the actor thread *before* dropping the command sender. Dropping the sender first makes the actor see `recv() == None` and record `turn.cancelled` reason `channel closed` instead of `shutdown`.

4. `TurnHandle` subscribes at the current seq (`EventBus::subscribe_from(next_seq)`), not 0. Subscribing from 0 means a wait on a long session can walk past `history_capacity` and return `HistoryUnavailable`. Keep `subscribe()` (from 0) only for lag-resync tests.

5. The golden fixture compares normalized `(seq, kind, payload)`; `event_uid` and `recorded_at_ms` are volatile. Do not put timestamps or random ids in payloads. And the one-writer registry keys on `std::path::absolute(root) + session_id`, so each integration test needs its own tempdir.

Also: workspace clippy denies `redundant_closure_for_method_calls`, so poison handling is `unwrap_or_else(std::sync::PoisonError::into_inner)`.
