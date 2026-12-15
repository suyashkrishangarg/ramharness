# ramharness

The ramharness is a headless Rust agent runtime. This workspace is derived
from the pinned OpenAI Codex CLI fork
`f970f4be6783428af0d39527102917a5305c71d7` (Apache-2.0) and is being refactored
into the ramharness seam kernel.

- Attribution: see [LICENSE](LICENSE) and [NOTICE](NOTICE). The fork is kept
  under its original Apache-2.0 license.
- Engine scope and prune policy: [ENGINE_ALLOWLIST.md](ENGINE_ALLOWLIST.md).
- Config location: `RAMHARNESS_HOME`, defaulting to `~/.ramharness` (`CODEX_HOME` is
  accepted as a deprecated fallback).
- Decision record: `../docs/adr/0003-fork-gate.md` (keep and refactor),
  `../docs/adr/0004-engine-workspace.md` (this workspace).

## Build and run

Rust 1.99.1 with the MSVC toolchain on Windows.

```powershell
cd engine
cargo build -p ramharness-cli
cargo test -p ram-protocol -p ram-events -p ram-seams -p ram-runtime -p ramharness-cli
.\target\debug\ramharness.exe --version
.\target\debug\ramharness.exe doctor
```

`ramharness` is the engine binary. It is headless: `ramharness exec "<prompt>"` runs one
non-interactive turn using the same exec loop that the fork's `codex exec`
provides, with the provider and sandbox configuration read from
`$RAMHARNESS_HOME/config.toml`.

`cargo build` at the workspace root builds `crates/ram-cli` and its dependency
closure (`default-members`). Passing explicit `-p` selectors builds or tests
other crates.

## Layout

| Path | Contents |
| --- | --- |
| `crates/ram-protocol` | Schema version, negotiation and the JSON-RPC error registry |
| `crates/ram-events` | Event envelope plus an append-only JSONL log with replay and torn-tail recovery |
| `crates/ram-seams` | Typed seam registry: definitions, providers and lookup |
| `crates/ram-runtime` | Profile compilation, runtime generations and session pinning |
| `crates/ram-cli` | The `ramharness` binary (`exec`, `doctor`) |
| `core/`, `exec/`, `protocol/`, `sandboxing/`, ... | Kept fork crates: session loop, tools, sandbox, MCP, protocol |

Everything under `crates/ram-*` is ramharness code. Everything else is inherited from
the fork and is replaced behind seams checkpoint by checkpoint.

## What is not here

The TUI, the interactive CLI, cloud tasks, the voice host, code-mode host,
realtime WebRTC, the V8 proof of concept and the upstream Bazel/Nix build are
not part of the engine workspace. See [ENGINE_ALLOWLIST.md](ENGINE_ALLOWLIST.md)
for the exact list and the rationale.
