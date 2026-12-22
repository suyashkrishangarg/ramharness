# The ramharness engine

A headless agent runtime in Rust: one program, `ramharness`, that the terminal UI, the desktop app
and the VS Code extension all use.

## Build and test

Rust 1.99.1; on Windows with the MSVC toolchain.

```sh
cd engine
cargo build                    # the ramharness program
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

## The crates

| Crate | What it does |
| --- | --- |
| `ram-cli` | The `ramharness` program: commands and the terminal UI |
| `ram-server` | The JSON-RPC control plane, model providers, sessions of the app |
| `ram-agent` | The agent loop: prompts, model calls, context, skills, hooks, plugins, subagents |
| `ram-core` | Sessions and turns, and rebuilding a conversation from its log |
| `ram-events` | The append-only event log and its index |
| `ram-tools` | File, search and shell tools |
| `ram-policy` | Permission rules and managed policy |
| `ram-sandbox` | The sandbox on Windows, Linux and macOS |
| `ram-checkpoint` | Checkpoints and rewind |
| `ram-mcp` | Connectors (MCP) and their sign-in |
| `ram-computer` | The screen, mouse and keyboard |
| `ram-context` | The project's instruction files |
| `ram-rag` | The code index |
| `ram-protocol`, `ram-seams`, `ram-runtime` | Protocol versions, and which parts a session is built from |

Data lives in `~/.ramharness`, or in the folder `RAMHARNESS_HOME` names. A `.env` file there is
loaded at the start. Settings and commands: [docs/cli.md](../docs/cli.md).

The engine began as a fork of OpenAI's Codex CLI; see [NOTICE](NOTICE) and
[ADR 0064](../docs/adr/0064-codex-removed.md).
