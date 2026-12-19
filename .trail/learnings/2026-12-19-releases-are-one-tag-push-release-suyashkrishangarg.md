---
title: "Releases are one tag push: release-assets.ps1 builds every file; install.ps1 needs the CLI zip on the latest release"
author: Suyashkrishangarg
date: 2026-12-19
branch: main
cost: { minutes: 8, tokens: 30311 }
id: l-01b34d8e
scope: repo
status: active
replaces: l-6eda7fe8
src: agent
touches:
  - scripts/release-assets.ps1
  - ".github/release-notes.md"
  - ".github/workflows/release.yml"
  - engine/Cargo.toml
  - desktop/src-tauri/tauri.conf.json
  - desktop/package.json
  - ide/vscode/package.json
  - engine/.cargo/config.toml
  - scripts/install.ps1
---

## Decided
- scripts/release-assets.ps1 builds every release file into dist/release/: CLI zip + .sha256 (via package-release.ps1), install.ps1, the desktop installer under its versioned name AND as ramharness-setup-x64.exe, the VS Code .vsix, SHA256SUMS.txt. .github/workflows/release.yml runs it on a pushed v* tag (or workflow_dispatch, with dry_run to build and attach artifacts without publishing) and publishes with .github/release-notes.md ({TAG}/{VERSION} filled in) plus generated notes.
- One version everywhere: engine/Cargo.toml, desktop/src-tauri/tauri.conf.json, desktop/package.json, ide/vscode/package.json, and the tag. The script refuses a mismatch before building.
- Docs link releases/latest/download/ramharness-setup-x64.exe, a fixed name, so links never need a version bump.

## Tried and ruled out
- RUSTFLAGS='-C target-feature=+crt-static' in package-release.ps1: RUSTFLAGS replaces engine/.cargo/config.toml's rustflags, which already set +crt-static and the main thread's /STACK:8388608, so it dropped the 8 MB stack and forced a full rebuild. Removed; the script now checks the exe imports no VCRUNTIME140/MSVCP140 and reports the Cargo.toml version.
- A draft release for test runs: a draft for an existing tag clashes with the published release. dry_run uploads workflow artifacts instead.

## Watch out
- scripts/install.ps1 downloads the `*windows-x64.zip*` asset from the LATEST release; every release must carry it.
- Bumping the workspace version rebuilds every crate (about 10 minutes locally for release).
- The installer is not code-signed; SmartScreen warns on first run.
