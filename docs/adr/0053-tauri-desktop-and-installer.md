# ADR 0053: Tauri desktop app, one engine for app and CLI, Windows installer, monochrome TUI

Status: Accepted, 20 December 2026. Supersedes [ADR 0052](0052-desktop-and-tui-v2.md).

## Context

The owner found the egui desktop app and the TUI v2.1 hard to use and off-brand. They asked for a
desktop app with Claude Desktop's features and settings, generative UI
([OpenUI](https://www.openui.com/)), a design taken from the two logos in
[docs/brand](../brand) (monochrome, soft curves, no brand accent), an installer, and an answer to
whether the CLI and the desktop app should be separate.

## Decision

### 1. Desktop app on Tauri 2 (`desktop/`)

React 18 and TypeScript in WebView2, with a thin Rust shell. egui could not reasonably host OpenUI's
React components, Markdown with highlighting, or the settings surface; WebView2 ships with
Windows, so the cost is a webview, not a bundled Chromium. The app stays a client: it starts
`ramharness serve --stdio` and speaks JSON-RPC. Two engine flags were added for it:

- `serve --trust-workspace`: without it every workspace shell expansion, hook, plugin and MCP call
  was denied as untrusted. The app asks once per folder and remembers the answer.
- `--append-system-prompt-file`: the OpenUI system prompt (about 37k characters) is longer than the
  Windows command line allows.

### 2. Two programs, one engine

`ramharness` (engine and CLI: `chat`, `exec`, `serve`) and `ramharness-desktop` stay separate
programs, the way Claude Desktop and Claude Code are. The desktop installer bundles the engine
as a Tauri sidecar next to the app and adds the install folder to the user PATH, so one install
gives both; the owner confirmed on 20 December 2026 that they ship together, not as separate
products. `scripts/install.ps1` (CLI only, for servers and CI) installs to the same folder, so a
machine has one `ramharness` either way. Reasons: the engine stays headless and
testable on its own, the TUI works over SSH and in CI, and the app never drifts from the engine
because it ships the exact engine it was built with.

### 3. Windows installer (NSIS, current user)

`npm run installer` (`tauri build`) copies `engine/target/release/ramharness.exe` into
`src-tauri/binaries/` ([prepare-engine.mjs](../../desktop/scripts/prepare-engine.mjs)) and builds a
per-user NSIS installer: no admin rights, installs to `%LOCALAPPDATA%\ramharness`. The app's own
file is `ramharness-desktop.exe` (`mainBinaryName`), so it cannot clash with the engine's
`ramharness.exe` in the same folder. [installer.nsh](../../desktop/src-tauri/installer.nsh) adds
and removes the PATH entry by editing `HKCU\Environment\Path` unexpanded, so other entries keep
their `%VARIABLE%` form. MSI was dropped: it cannot run the PATH step the same way and one
installer is simpler to test.

### 4. TUI redesign (`engine/crates/ram-cli/src/chat/`)

Still hand-rolled on crossterm (ADR 0044), not ratatui: inline scrollback is the design, and
the redesign did not need a widget library.

- Monochrome palette. The terracotta accent was dropped; colour only carries meaning (red failed or
  removed, green added, yellow needs you). Inline code is a faint grey chip, not a hue.
- Each tool call is one block, committed when it finishes: `● Read calc.py`, then a one-line
  result that says what a person wants to know (`6 lines`; a command's first output line, or on
  failure its exit code and the line that names the error, without the engine's advice to the
  model), or the diff for edits and writes. Running calls show with a spinner in the live area, so
  parallel calls are never shown with each other's results.
- Paths are relative to the workspace; long model text wraps with a hanging indent.
- A short header (name, version, model, mode, folder) and a dim footer per turn:
  `✓ Worked 9s · 32.5k tokens` or `■ Stopped after 4s`.

## Consequences

- Desktop: vitest and `tsc` pass; tested end to end in the real app on NIM Nemotron 3.5 Super
  (trust, approvals, undo, plan mode, questions, generative UI, settings).
- TUI: ram-cli unit tests (50) and integration tests (24) pass with clippy `-D warnings`; checked
  in Windows Terminal on a bug-fix task against NIM.
- The installer is 16.9 MB. Installed: the engine 65 MB, the app 5.3 MB. Silent install,
  reinstall (no duplicate PATH entry) and uninstall (folder removed, PATH restored byte for byte
  with its registry type) were verified on Windows 11; the installed app found and started its
  bundled engine.
- Auto-update came with v0.3.3 (ADR 0055) and the Mac app with v0.4.1. Code signing and a Linux
  desktop app are not done yet (docs/release.md, "Code signing").
