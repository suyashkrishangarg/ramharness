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
