---
title: OpenCode via npm shim truncates long prompts on Windows
author: Suyashkrishangarg
date: 2026-12-19
branch: main
cost: { minutes: 15 }
id: l-10affb9e
scope: repo
status: active
src: agent
touches:
  - harness/polyglot/run.py
---

On Windows, npm installs opencode as a .cmd shim. Running it through cmd.exe (shell=True) cuts the command line at 8191 chars, so a long exercise prompt (beer-song) failed with 'The command line is too long' and OpenCode never saw the task, which counted as a model fail. run.py now calls node_modules/@opencode/cli/bin/opencode.exe directly with no shell (CreateProcess allows ~32k). Check benchmark logs for runner errors before trusting a FAIL.

Worse than the length limit: cmd.exe also cut each argument at its first newline, so every OpenCode task got only the prompt's first line ('# Instructions') and the model guessed from the stub. A full NIM run scored 0/21 for that reason, and the earlier Gemini smoke PASS was a lucky guess. Checked after the fix: a 4-line prompt asking for the word on the last line got that word back.
