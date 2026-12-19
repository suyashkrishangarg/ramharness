# ramharness Desktop

A fast, low-resource native Rust desktop client for `ramharness`, inspired by Claude Desktop's calm warm workspace and OpenCode's native GPU architecture — **zero Chromium, zero WebView2, zero Node**.

## Architecture

- Built on **`eframe` / `egui` 0.38** with the lightweight **`glow` (OpenGL)** backend (MIT/Apache-2.0, `unsafe_code = "forbid"`).
- **Measured on Windows 11 x64:** **8.20 MB** release binary, **96.0 MB** RAM working set (down from 14.56 MB / 354.1 MB under `wgpu`). See [ADR 0052](../docs/adr/0052-desktop-and-tui-v2.md).
- Lives in its own Cargo workspace (`desktop/`) so it never bloats the headless `engine/` binary.
- Spawns `ramharness serve --stdio` in the background and communicates via newline-delimited JSON-RPC 2.0 using only `std::process`, `std::io`, and `std::thread`.

## Features

- **Claude-Desktop-inspired warm themes:** dark obsidian and light parchment cream, single terracotta accent (`#D97757`), zero neon/purple.
- **Two-pane layout + file drawer:** left rail for sessions (with live event counts), provider/model switching, permission mode, plan mode, network toggle, workspace settings, and live context meter; centered 780px reading column; toggleable right workspace files drawer (click a file to insert `@path`).
- **Rich Markdown & tool cards:** fenced code blocks with language tag and Copy button, headings, bullets, inline `code`, collapsible tool cards with status dots, and inline green/red diff previews for `edit` and `apply_patch`.
- **Approvals, questions, palette & steering:** inline approval banner (`Allow` / `Deny`), interactive `ask/question` card, `Ctrl+K` command palette, and Enter-to-steer during a running turn (`Esc` interrupts).

## Build & Run

```powershell
cd desktop
cargo test
cargo run --release
```

Make sure `ramharness` is either on your `PATH` or built in `../engine/target/debug/ramharness.exe` / `release/ramharness.exe` (configurable in **Workspace** settings in the sidebar).
