# ramharness Desktop

A fast, low-resource native Rust desktop client for `ramharness`, inspired by Claude Desktop's calm warm workspace and OpenCode's native GPU architecture — **zero Chromium, zero WebView2, zero Node**.

## Architecture

- Built on **`eframe` / `egui` 0.38** (GPU-accelerated, MIT/Apache-2.0, `unsafe_code = "forbid"`).
- Lives in its own Cargo workspace (`desktop/`) so it never bloats the headless `engine/` binary.
- Spawns `ramharness serve --stdio` in the background and communicates via newline-delimited JSON-RPC 2.0 using only `std::process`, `std::io`, and `std::thread`.

## Features

- **Claude-Desktop-inspired warm themes:** dark obsidian and light parchment cream, single terracotta accent (`#D97757`), zero neon/purple.
- **Two-pane layout:** left rail for sessions, provider/model switching, permission mode, plan mode, network toggle, and live context meter; centered 780px reading column.
- **Interactive tool cards:** collapsible cards with status dots and inline green/red diff previews for `edit` and `apply_patch`.
- **Approvals & steering:** inline approval banner (`Allow` / `Deny`), and pressing `Enter` while a turn runs steers the agent immediately (`Esc` interrupts).

## Build & Run

```powershell
cd desktop
cargo test
cargo run --release
```

Make sure `ramharness` is either on your `PATH` or built in `../engine/target/debug/ramharness.exe` / `release/ramharness.exe` (configurable in **Workspace & exe settings** in the sidebar).
