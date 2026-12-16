---
title: Windows PowerShell 5.1 and small local models
author: Suyashkrishangarg
date: 2026-12-16
branch: main
id: l-6fda5978
scope: repo
status: active
src: agent
touches:
  - engine/crates/ram-agent/src/profile.rs
  - engine/crates/ram-tools/src/dispatch.rs
---

On hosts without PowerShell 7, the pwsh tool runs Windows PowerShell 5.1 (ShellInventory falls back to powershell.exe), where && and || are parse errors. A Qwen3.5-2B model sent 'cd <dir> && python ...' 35-51 times, even alternating two variants, because the tool was described only as 'PowerShell' and the remedy said 'fix the command'. Naming the shell as 5.1 in the tool description and runtime line (Profile::build, WINDOWS_POWERSHELL) made the model use ';' from its first call. Keep that description, and keep the specific remedy in windows_powershell_chaining. RepeatGuard counts per call across a failure streak, not only back to back, because the model alternated.
