---
title: A sandbox entry on the interactive desktop breaks Chromium
author: Suyashkrishangarg
date: 2026-12-21
branch: main
id: l-45700743
scope: repo
status: active
src: agent
touches:
  - engine/crates/ram-sandbox/src/appcontainer.rs
  - engine/crates/ram-sandbox/src/bin/ram-appcontainer-helper.rs
---

Black desktop window, and Brave/Edge/WebView2 not opening at all until a restart: chrome_debug.log shows the GPU process dying with 0xE0000008, then 'GPU process isn't usable. Goodbye.' It looks like a driver or memory problem and is neither. The cause was one access entry for a single AppContainer SID on the interactive window station and desktop: Chromium's GPU sandbox cannot start while it is there (9 crashes with it, 0 after removing only it, no restart). ram-appcontainer-helper added it on every run and ended with process::exit, which skips Drop, so every engine test run left one. Do not grant a single container the interactive desktop: ALL APPLICATION PACKAGES is already allowed there, and the console and PowerShell start fine without more. To look: list the window station's DACL for a long S-1-15-2-... SID; --disable-gpu-sandbox starting cleanly confirms it.
