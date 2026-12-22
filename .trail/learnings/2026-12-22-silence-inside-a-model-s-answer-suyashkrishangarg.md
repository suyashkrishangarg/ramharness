---
title: "Silence inside a model's answer is not a stall"
author: Suyashkrishangarg
date: 2026-12-22
branch: main
id: l-e77b6af2
scope: repo
status: active
src: agent
touches:
  - engine/crates/ram-agent/src/openai.rs
---

The 90 s idle limit in openai.rs cut off healthy answers. NIM sends the tool calls of Nemotron 3.5 Super VL and Lightning whole, so patience.rs must allow 300 s once an answer has begun: a 21 KB file in one call was 51 s of silence, measured by timing the gaps between chunks. We first took the retries for a slow provider and lowered the limit; the numbers ruled that out, because a live request starts within 1 s. Comment lines (': waiting') did not count as life either, since eventsource swallows them, so next_part watches the raw bytes. Do not go back to one limit for both cases.
