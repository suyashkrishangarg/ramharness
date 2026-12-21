---
title: AppContainer fails on 8.3 short TEMP paths
author: Suyashkrishangarg
date: 2026-12-21
branch: main
id: l-00745c0f
scope: repo
status: active
src: agent
touches:
  - engine/crates/ram-sandbox/src/appcontainer.rs
  - engine/crates/ram-sandbox/tests/appcontainer.rs
---

GitHub's Windows runners set TEMP to an 8.3 short path (C:\Users\RUNNER~1\...). Inside an AppContainer, PowerShell cannot expand a short name because that needs listing parent folders the container cannot read, so every AppContainer test failed with 'Access to the path ... is denied' on runners while passing locally. It is not a runner permission problem. Reproduce locally by setting TMP and TEMP to a folder's short name (dir /x shows it). Fix: AppContainerBackend::run starts the process in dunce::canonicalize(cwd), and tests use long workspace paths, as workspace_policy already does. Also: PowerShell wraps errors at the console width, so denials_from_output classifies by the whole error record, not one line.
