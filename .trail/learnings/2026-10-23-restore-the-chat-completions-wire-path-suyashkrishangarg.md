---
title: Restore the Chat Completions wire path
author: Suyashkrishangarg
date: 2026-10-23
branch: main
id: l-9db225e3
scope: repo
status: active
src: agent
---

C0.3 restores the Chat wire as a parallel ResponseEvent producer, not a gateway and not a second turn loop. Three things cost time and will cost it again: (1) the Chat SSE parser must emit OutputItemAdded(Message) before any OutputTextDelta or the debug turn loop panics with 'OutputTextDelta without active item'; (2) a bare EOF is not completion - only a seen finish_reason or an explicit data: [DONE] may emit Completed, otherwise a dropped connection would look like a finished turn; (3) the remote thread-config proto is a backend contract, so chat maps to Unspecified in the test helper instead of extending the proto. Freeform tools cannot be sent as custom tools on this wire: advertise them as a single required input string and convert calls back to CustomToolCall. Usage may omit total_tokens, so derive it from prompt+completion. Also: PowerShell 5 '>' writes UTF-16, so generate the fork patch with git diff --output=<path>, and verify with git apply --check -R.
