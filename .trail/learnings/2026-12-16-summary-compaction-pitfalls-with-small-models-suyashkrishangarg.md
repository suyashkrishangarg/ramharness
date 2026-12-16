---
title: Summary compaction pitfalls with small models
author: Suyashkrishangarg
date: 2026-12-16
branch: main
id: l-83e11b73
scope: repo
status: active
src: agent
touches:
  - engine/crates/ram-agent/src/agent_loop.rs
---

Three things made compaction loop on a 2B local model (2026-12-16) and are deliberate in compact.rs: (1) plan() never summarizes away the latest step, because the model just asked for those results and re-requests them; (2) render() passes each tool output's head AND tail to the summarizer, because answers often sit at the end (last line, test summary) and head-only summaries lost them; (3) threshold summaries are capped per turn (Profile::max_compactions_per_turn) and an earlier summary is labelled so the summarizer carries it forward. One tool output is also cut to ~25% of the window (fit_output) since a single 34 KB read cannot fit an 8k window. A 2B model is still a poor summarizer; the fix is routing summaries to a stronger model, not more prompt text.
