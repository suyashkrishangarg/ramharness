---
title: "Desktop installer and TUI testing: sidecar needs prepare-engine, app exe must not be ramharness.exe, agent shells set NO_COLOR"
author: Suyashkrishangarg
date: 2026-12-19
branch: main
cost: { minutes: 34, tokens: 253645 }
id: l-9e033736
scope: repo
status: active
src: agent
touches:
  - PROGRESS.md
  - desktop/.gitignore
  - desktop/README.md
  - desktop/index.html
  - desktop/package-lock.json
  - desktop/package.json
  - desktop/public/mark.svg
  - desktop/scripts/genui-prompt.mjs
  - desktop/src-tauri/Cargo.lock
---

## Decided
- The desktop installer bundles the engine as a Tauri sidecar (bundle.externalBin "binaries/ramharness"). desktop/scripts/prepare-engine.mjs copies engine/target/release/ramharness.exe to src-tauri/binaries/ramharness-<host triple>.exe; it runs from beforeBuildCommand (--release) and beforeDevCommand (release or debug). src-tauri/binaries/ is gitignored.
- mainBinaryName is "ramharness-desktop" in tauri.conf.json: the installed app and the engine share one folder, and with productName "ramharness" the app's exe could take the engine's name.
- NSIS only (MSI dropped). desktop/src-tauri/installer.nsh adds/removes $INSTDIR on HKCU\Environment\Path, read unexpanded and written back with its original registry kind.

## Tried and ruled out
- [Environment]::Get/SetEnvironmentVariable('Path','User') for the PATH hook: it expands %VARS% on read and writes REG_SZ, which would rewrite the user's PATH entries.

## Watch out
- tauri-build fails if the externalBin file is missing, so build the engine before `npm run tauri dev` or `npm run installer`.
- Claude Code's shells set NO_COLOR=1; a TUI launched from them (wt.exe from PowerShell) renders with no colour. Remove-Item Env:NO_COLOR before launching to see what users see.
- A running ramharness.exe (TUI window, desktop app's engine) locks engine/target/debug/ramharness.exe and cargo build fails with os error 5.
- A machine with the older CLI install in %LOCALAPPDATA%\Programs\ramharness has it earlier on PATH than the desktop installer's %LOCALAPPDATA%\ramharness.
