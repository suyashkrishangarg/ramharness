---
title: VS Code extension over serve --stdio
author: Suyashkrishangarg
date: 2026-12-19
branch: main
cost: { minutes: 40 }
id: l-537cd995
scope: repo
status: active
src: agent
---

Two things a serve --stdio client must do that are easy to miss. 1) Call session/attach after session/start or session/resume: approval/request and ask/question notifications are broadcast only to attached clients, so an unattached client makes every asked call wait until the approval times out. 2) A call the policy denies is logged as tool.denied with no tool.started before it, because it never ran; a client that only updates tool items it saw start drops denials. Also: Gemini sometimes answers a denied-looking request with ask_user first, so a live test must answer questions too, and on Windows the sandbox can hold the test folder for a moment after the engine exits, so cleanup needs retries.
