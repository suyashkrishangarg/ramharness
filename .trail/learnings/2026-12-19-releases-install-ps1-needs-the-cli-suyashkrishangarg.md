---
title: "Releases: install.ps1 needs the CLI zip on the latest release; package-release.ps1's RUSTFLAGS drops the engine's /STACK flag"
author: Suyashkrishangarg
date: 2026-12-19
branch: main
cost: { minutes: 22, tokens: 47933 }
id: l-6eda7fe8
scope: repo
status: active
src: agent
touches:
  - README.md
  - docs/guide.md
  - engine/Cargo.lock
  - engine/Cargo.toml
  - ide/vscode/package-lock.json
  - ide/vscode/package.json
  - PROGRESS.md
  - desktop/.gitignore
  - desktop/README.md
  - desktop/package.json
---

## Decided
- A release carries: the desktop installer (desktop: npm run installer), the CLI zip + .sha256 (scripts/package-release.ps1), install.ps1, the VS Code .vsix and SHA256SUMS.txt. v0.3.0 was made this way by hand with `gh release create`.
- Engine (engine/Cargo.toml workspace version), desktop (tauri.conf.json, package.json) and ide/vscode versions move together; the release tag matches them.

## Watch out
- scripts/install.ps1 downloads the `*windows-x64.zip*` asset from the LATEST release. A release without the CLI zip breaks it for everyone.
- package-release.ps1 sets $env:RUSTFLAGS='-C target-feature=+crt-static' when it builds. RUSTFLAGS replaces engine/.cargo/config.toml's rustflags, which already have +crt-static AND link-arg=/STACK:8388608, so its build loses the 8 MB main-thread stack. Build with plain `cargo build --release -p ramharness-cli` and run package-release.ps1 -NoBuild (or fix the script).
- The GitHub `release` workflow builds only the CLI zip, not the desktop installer; the installer is built and uploaded by hand.
- README and docs/guide.md link the installer by its versioned file name under releases/latest/download/; update the link each release.
- Bumping the workspace version rebuilds every crate: about 10 minutes for a release build.
- The installer is not code-signed; SmartScreen warns on first run.
