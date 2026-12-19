# ADR 0052: TUI v2.1 and Native Rust Desktop App (`eframe`/`egui` on `glow`)

Status: Superseded by [ADR 0053](0053-tauri-desktop-and-installer.md), 20 December 2026. The egui
app was replaced by a Tauri 2 app and the TUI palette by the monochrome brand palette.

## Context

The user reported that `ramharness chat` v1 was hard to use and asked for:
1. A terminal UI closer to Claude Code and OpenCode (visual hierarchy, rounded composer, live slash-command menu, inline diffs, clear mode state).
2. A fast, low-resource, Claude-Desktop-style desktop application — inspired by OpenCode's native Rust desktop direction, avoiding Chromium/Electron overhead.

## Decision

### 1. Terminal UI v2.1 (`engine/crates/ram-cli/src/chat/`)
- **Palette:** warm neutral truecolor palette with a single terracotta accent (`#D98E54`), slate borders, and dynamic steel-blue/amber border states for running turns and plan mode (zero neon/purple).
- **Layout:** framed header card (`ramharness 0.2.0`, model, mode, workspace, key legend), rounded multi-line composer box (`╭─ ... ─╮` / `│ ❯ ...` / `╰─ ... ─╯`), and bordered approval cards.
- **Discovery & speed:** live filtered `/` command popup below the composer with `Up`/`Down` selection and `Enter`/`Tab` completion, context-usage meter bar (`▓▓░░░░ 32%`), and inline colored `+`/`-` diff previews for `edit` and `apply_patch`.

### 2. Native Rust Desktop App (`desktop/`)
- **Stack:** standalone Cargo workspace using `eframe`/`egui` `0.38` with the **`glow` (OpenGL)** backend (default `wgpu` backend disabled after live Windows measurement showed `354.1 MB` RAM working set under `wgpu`). `unsafe_code = "forbid"`.
- **Architecture:** spawns `ramharness serve --stdio` in a background thread speaking newline-delimited JSON-RPC 2.0 over `std::process`/`std::io` — zero async runtime inside the GUI, zero Chromium, zero WebView2, zero Node.
- **Design:** Claude-Desktop-inspired dark obsidian and light parchment themes, two-pane layout (resizable sidebar rail + centered 780px reading column + pinned bottom composer + toggleable right workspace file drawer), rich Markdown rendering with Copy buttons on code blocks, collapsible tool cards with inline colored diffs, inline approval and `ask/question` cards, and `Ctrl+K` command palette.

## Consequences

- `ramharness-desktop` builds cleanly with zero warnings (`clippy --all-targets -- -D warnings`), passes 3/3 tests (including a live round-trip against `ramharness.exe serve --stdio --provider echo`), and is isolated from `engine/`'s headless binary closure.
- Switching from `wgpu` to `glow` reduced the Windows release binary from **14.56 MB → 8.20 MB (-44%)** and RAM working set from **354.1 MB → 96.0 MB (-73%, 3.7× lighter)**.
- Visual inspection of `desktop-v1-preview.png` caught light-theme widget bleed (from Windows system theme overriding `egui::Theme::Dark`) and taskbar overlap at 125% DPI; both were fixed and verified in `desktop-v3-preview.png`.
- Future work: syntax highlighting inside Markdown code blocks, native OS folder picker, streaming token diffs, and Windows/macOS/Linux desktop packaging.
