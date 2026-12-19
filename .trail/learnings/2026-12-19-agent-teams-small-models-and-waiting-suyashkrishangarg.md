---
title: "Agent teams: small models and waiting"
author: Suyashkrishangarg
date: 2026-12-19
branch: main
id: l-5042e916
scope: repo
status: active
src: agent
touches:
  - engine/crates/ram-agent/tests/hooks.rs
---

- Gemini 3.5 flash lite will not end its turn to wait for teammates, even when told the turn waits. It polls with `echo "waiting"`, up to 18 calls. An explicit blocking tool (`team_wait`, like `job_output`'s wait) fixed it: two calls, then the answer.
- Given a `stop_teammate` tool, the same model stopped teammates right after starting them. Once it passed `force: true` to get past a "still working" guard, then answered with made-up numbers. The stop tool was removed; teammates live until the lead's session closes, as in Claude Code.
- Don't push a "[stopped]" notice to the lead's inbox. It woke the lead for an extra step, and the final answer printed twice.
- In Rust test strings, a `\` line continuation strips the next line's leading whitespace. An indented Python `if`/`else` body in a hook script became an IndentationError, so the hook gave no verdict, and the failure looked like the code under test was broken. Write such scripts without indented blocks (use conditional expressions), or use `\x20`.
