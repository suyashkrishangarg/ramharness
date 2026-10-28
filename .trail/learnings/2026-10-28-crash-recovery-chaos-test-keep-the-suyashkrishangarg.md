---
title: "Crash recovery chaos test: keep the sleeper out of the job"
author: Suyashkrishangarg
date: 2026-10-28
branch: main
id: l-05acbbb0
scope: repo
status: active
src: agent
touches:
  - engine/crates/ram-core/src/history.rs
  - engine/crates/ram-events/src/segment.rs
---

C1.6's 50-trial chaos test re-invokes its own test binary (--exact chaos_child_writes_and_sleeps) so the parent can kill a real process mid-turn. Two traps: (1) the sleeper recorded in tool.started must be spawned outside the child's job object. ProcessGuard::identity reads the creation time without assigning; ProcessGuard::attach assigns the child to the job, and kill-on-close removes the tree, so recovery's reap is never exercised. (2) Call history_from_log before SessionLog::open: open appends turn.interrupted and closes the dangling turn, after which the synthesized crash notice disappears and only the durable system.notice remains. session.started must keep the C1.3 golden payload, so add interrupted_turns/interrupted_tools/unclean/reaped_processes only when RecoveryReport::was_unclean().
