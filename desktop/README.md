# ramharness desktop

The desktop app for ramharness: projects and chats, tool steps with diffs, approvals, questions,
plan mode, undo, editing a sent message, side chats, artifacts, scheduled tasks, Git changes with
commit and pull requests, chats in their own worktree, a terminal, a preview of your local server, a
quick question from any app, token usage, generative UI ([OpenUI](https://www.openui.com/)) and
full settings. It is a client of the engine: it starts `ramharness serve --stdio` and talks
JSON-RPC to it. All agent work (models, tools, sandbox, sessions) happens in the engine.

Stack: [Tauri 2](https://tauri.app/) (Rust shell, WebView2 on Windows), React 18, TypeScript, Vite.
Design follows the house style in [docs/brand/house-style.md](../docs/brand/house-style.md): a calm
pixel afternoon of bone paper, ink and moss, with the tokens in `src/styles/tokens.css`.

## The app and the CLI

You install them together: one installer gives you both. Inside, they are two programs that share
one engine:

- `ramharness` (the engine and CLI, built from [engine/](../engine)) is the terminal app
  (`ramharness chat`), the headless runner (`ramharness exec`) and the server the desktop uses.
- `ramharness-desktop` is this app.

The installer bundles the engine next to the app and adds the install folder to your user PATH,
so after installing the desktop app `ramharness` works in any new terminal too.
`scripts/install.ps1` (CLI only, for machines without a desktop) uses the same folder.

## Install

Download [ramharness-setup-x64.exe](https://github.com/suyashkrishangarg/ramharness/releases/latest/download/ramharness-setup-x64.exe)
from the latest release and run it. It installs for the current user (no admin rights) to
`%LOCALAPPDATA%\ramharness`, adds a Start menu entry, and puts `ramharness` on PATH. Uninstall
from Windows Settings → Apps; that also takes it off PATH. WebView2 ships with Windows 10 and 11;
the installer fetches it if it is missing.

API keys you enter in Settings → API keys are stored in Windows Credential Manager.

From v0.3.3 the app updates itself (ADR 0055). It checks a few seconds after it starts and
downloads a newer release in the background. The sidebar then shows **Restart to update**, which
waits while a turn is running. Settings → About has **Check for updates**. The update is the
release's installer, signed for the Tauri updater; it runs without questions and skips the
first-install setup of Node.js, trail and ego lite.

## Build

Needs Node 20+, Rust (stable, MSVC) and the Tauri prerequisites.

```powershell
# 1. The engine, which the installer bundles
cd engine
cargo build --release --package ramharness-cli

# 2. The app
cd ..\desktop
npm install
npm run tauri dev        # run from source (uses the debug or release engine)
npm run installer        # build the installer
```

`npm run installer` signs the installer for the updater when `TAURI_SIGNING_PRIVATE_KEY` and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` are set ([docs/release.md](../docs/release.md)); without them,
build with `npm run installer -- --config '{"bundle":{"createUpdaterArtifacts":false}}'`.
`npm run installer` copies the release engine into `src-tauri/binaries/` (via
[scripts/prepare-engine.mjs](scripts/prepare-engine.mjs)) and writes the installer to
`src-tauri/target/release/bundle/nsis/`. The PATH step is in
[src-tauri/installer.nsh](src-tauri/installer.nsh).

When it runs, the app looks for the engine in this order: the path set in Settings → Engine, next to
the app, a checkout's `engine/target/{release,debug}`, `%LOCALAPPDATA%\ramharness`, then PATH.

## Tests

```powershell
npm test                 # vitest
npx tsc --noEmit         # types
cd src-tauri; cargo clippy --all-targets -- -D warnings
```
