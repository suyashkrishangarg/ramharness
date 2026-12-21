---
title: AppContainer PowerShell needs its own PSModulePath
author: Suyashkrishangarg
date: 2026-12-21
branch: main
id: l-824800da
scope: repo
status: active
src: agent
touches:
  - engine/crates/ram-sandbox/src/policy.rs
---

Inside an AppContainer, Windows PowerShell 5.1 with no PSModulePath in its environment reads the machine list from the registry. If any folder in it is unreadable to the container (GitHub's Windows runners list C:\Modules\az_* first), command discovery fails after ~20 s and even Set-Content is 'not recognized'; Import-Module by path still works and pwsh 7 is fine. Found only with a diagnostic workflow on a runner (Server 2025); a Windows 11 dev box passes. required_windows_environment now sets PSModulePath to System32\WindowsPowerShell\v1.0\Modules and Program Files\WindowsPowerShell\Modules. Separate, unfixed: 5.1 inside the container starts at C:\ and Set-Location into the workspace is denied, because its file provider reads parent folders.
