---
title: Gemini free quota runs out mid-benchmark and every task fails silently
author: Suyashkrishangarg
date: 2026-12-19
branch: main
cost: { minutes: 20 }
id: l-02f78b3e
scope: repo
status: active
src: agent
touches:
  - harness/polyglot/run.py
---

A full 34-exercise polyglot run on gemini-3.5-flash-lite (free key) ran out of daily quota about 15 tasks in: HTTP 429 'You exceeded your current quota'. After that every task's stub stayed untouched and failed, and the 60 s retries could not help because the quota is daily, not per minute. Before reporting a table, count 429 / RESOURCE_EXHAUSTED per log; if most tasks have them the run is invalid. NVIDIA NIM nemotron-3.5-super-vl-120b answered in ~1.3 s with no 429s at 4 parallel jobs.
