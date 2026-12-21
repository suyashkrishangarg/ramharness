---
title: Desktop updater key and release secrets
author: Suyashkrishangarg
date: 2026-12-21
branch: main
id: l-164a4036
scope: repo
status: active
src: agent
touches:
  - desktop/src-tauri/tauri.conf.json
  - scripts/release-assets.ps1
  - ".github/workflows/release.yml"
---

The Tauri updater trusts only the Ed25519 public key in tauri.conf.json plugins.updater.pubkey. Its private half was generated on the owner's machine into %USERPROFILE%\.tauri\ramharness-updater.key, with the password in ramharness-updater.password beside it, never in the repo. The release workflow passes them as TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PASSWORD and runs release-assets.ps1 -RequireUpdater, so a release without the secrets fails instead of shipping an app with no update. Do not regenerate the key casually: installed apps can only accept updates signed by the old one. The NSIS hook checks $UpdateMode so updater runs skip setup-deps.ps1.
