---
title: Session index under concurrent processes
author: Suyashkrishangarg
date: 2026-12-16
branch: main
id: l-477e3191
scope: repo
status: active
src: agent
touches:
  - "engine/crates/ram-events/src/index.rs#SessionIndex"
---

Several ramharness processes opening one fresh session root at once failed immediately with SQLITE_BUSY 'database is locked', despite busy_timeout(5s) and WAL: creating the file and switching to WAL returned BUSY without waiting. SessionIndex::open now retries open_once on SQLITE_BUSY with backoff (test concurrent_opens_and_writes_on_a_fresh_root_succeed, which uses 6 threads with separate runtimes and pools). Don't drop the retry on the assumption that busy_timeout covers opening.
