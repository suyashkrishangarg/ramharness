# ramharness

**An open agent harness for coding and knowledge work: any model, local or cloud, in a sandbox,
with a session log you can replay.**

ramharness runs an AI agent that reads, edits and runs code. It works with local models (on
raminfer or Ollama) and with cloud models (NVIDIA NIM, Gemini, OpenAI, OpenRouter, or any
OpenAI-compatible API), and it can route between them. It reads Claude Code's settings, skills,
hooks, plugins, slash commands and custom agents as they are. Commands run in an
operating-system sandbox, on Windows 11 as well. Every step is written to a durable log you can
replay.

It is written in Rust and runs on Windows, Linux and macOS.

## Highlights

- **Any model, with routing.** Local and cloud providers behind one interface:
  - fallback chains for outages and rate limits;
  - escalation to a stronger model when a turn struggles;
  - a cheap model for summaries;
  - a tuned prompt and tool set for each model.
- **Safe by default.** Unless you choose full access, an OS sandbox for every command on Windows 11 (MXC), Linux (bubblewrap)
  and macOS (Seatbelt); Windows 10 has none yet. Commands have no network until you allow it; searching the web needs no approval. Permission modes and Claude Code's rule
  syntax.
- **Nothing is lost.** A durable, replayable event log. Crash recovery never re-runs a tool.
  Checkpoints and rewind.
- **Claude Code compatible.** Its skills, hooks (34 events), plugins, slash commands, output
  styles, custom agents, MCP servers and `.lsp.json` work unchanged.
- **The full agent tool kit:**
  - subagents and agent teams;
  - plan mode;
  - git worktrees;
  - background commands with live output;
  - scheduled prompts;
  - web fetch and search;
  - images;
  - desktop computer use;
  - language servers;
  - document skills for Word, Excel, PowerPoint and PDF.
- **Context that lasts.** A cache-stable prompt, plus four ways to free context: the agent
  clears outputs itself (keeping notes), automatic clearing, output caps, and compaction.
- **Works until it is done.** `/goal`, or `run --check "npm test" --for 8h`, goes on after the first "done": your test has to pass and a
  second look at the files has to find nothing missing.
- **Runs errands on the web.** A browser of its own compares shops, looks for flights and fills in forms, in a window
  you can watch. It asks once for each site, always before it orders or pays, and leaves passwords and cards to you.
- **Steer while it works.** Type during a turn and the agent reads it at its next step.
- **Built to be measured.** The same tasks, on the same model, go through ramharness, OpenCode and Claude Code ([results](docs/benchmarks.md)).
  `evolve` tunes the harness for each model and keeps only changes that score better.
- **In VS Code and Desktop.** A sidebar chat extension ([ide/vscode](ide/vscode/README.md)) with
  active-file/selection context, a diff view and undo for each turn, plus a desktop app
  ([desktop](desktop/README.md), Tauri 2, with approvals, plan mode, undo, generative UI and full
  settings, for Windows, macOS and Linux; its installers also put the `ramharness` CLI on PATH;
  [ADR 0053](docs/adr/0053-tauri-desktop-and-installer.md)).
- **Embeddable.** A JSON-RPC server (stdio, pipe, TCP, HTTP+SSE, WebSocket) with Python and
  TypeScript SDKs.

## Quick start

**Install on Windows 10/11 x64:** download and run
**[ramharness-setup-x64.exe](https://github.com/suyashkrishangarg/ramharness/releases/latest/download/ramharness-setup-x64.exe)** from the
[latest release](https://github.com/suyashkrishangarg/ramharness/releases/latest). One installer
gives you the desktop app and the `ramharness` command (added to your PATH), with no
administrator rights. It also sets up Node.js and trail. It is not code-signed yet, so SmartScreen may ask: **More info → Run anyway**.

**Install on macOS 13 or newer:** the installer for
[Apple silicon](https://github.com/suyashkrishangarg/ramharness/releases/latest/download/ramharness-macos-arm64.pkg) or
[Intel](https://github.com/suyashkrishangarg/ramharness/releases/latest/download/ramharness-macos-x64.pkg) brings the desktop
app and the `ramharness` command. Apple has not checked it, so the first time you need System
Settings → Privacy & Security → **Open Anyway**.

**Install on Linux (x64 and arm64):** a `.deb`
([x64](https://github.com/suyashkrishangarg/ramharness/releases/latest/download/ramharness-linux-x64.deb),
[arm64](https://github.com/suyashkrishangarg/ramharness/releases/latest/download/ramharness-linux-arm64.deb)), an `.rpm`
([x64](https://github.com/suyashkrishangarg/ramharness/releases/latest/download/ramharness-linux-x64.rpm),
[arm64](https://github.com/suyashkrishangarg/ramharness/releases/latest/download/ramharness-linux-arm64.rpm)) or an
AppImage from the [latest release](https://github.com/suyashkrishangarg/ramharness/releases/latest).
The packages bring the app, the command and Bubblewrap for the sandbox.

**Or from a terminal, on a Mac or Linux:** this picks the right files and checks them; without
`--app` it installs the command only.

```sh
gh release download --repo suyashkrishangarg/ramharness --pattern install.sh && bash install.sh --app
```

**CLI only** (servers, CI): the script checks the download's SHA-256, puts `ramharness.exe` in
`%LOCALAPPDATA%\ramharness` and adds it to your PATH:

```powershell
gh release download --repo suyashkrishangarg/ramharness --pattern install.ps1 --dir $env:TEMP --clobber
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:TEMP\install.ps1"
```

Or unzip `ramharness-<version>-windows-x64.zip` from the release yourself.

**Or build from source** with Rust (the toolchain version is pinned in `engine/rust-toolchain.toml`).
On Windows you also need the MSVC build tools.

```powershell
git clone https://github.com/suyashkrishangarg/ramharness.git
cd ramharness/engine
cargo build --release -p ramharness-cli
```

Pick a model and start:

```powershell
# Cloud: save a key once (or use your ChatGPT plan: ramharness chatgpt login)
ramharness keys add gemini
ramharness

# Local, with raminfer serving a model on 127.0.0.1:8080
ramharness chat --provider raminfer

# One prompt, for scripts and CI (NDJSON events on stdout)
ramharness run "list the TODOs in src/" --provider nim --json
```

Then run `ramharness doctor` to check the sandbox, shells and keys.

## Usage

| Command | What it does |
|---|---|
| `ramharness`, or `ramharness "fix the tests"` | The terminal UI, with a first message if you give one; `-c` goes on with the last chat here; or the [VS Code extension](ide/vscode/README.md) |
| `ramharness run "PROMPT"` (or `-p`) | One turn, for scripts; `-c` or `--resume` to go on with a session |
| `ramharness serve` | JSON-RPC server for editors, apps and SDKs |
| `ramharness rewind` | Restore the workspace to a checkpoint |
| `ramharness sessions`, `log ID --full` | List sessions; replay exactly what the model saw |
| `ramharness mcp`, `connectors` | Add MCP servers, or well-known ones by name |
| `ramharness keys add nvidia` | Save a provider's key for the terminal, the app and VS Code |
| `ramharness providers add` | Use any OpenAI-compatible server: Groq, DeepSeek, LM Studio, your own |
| `ramharness plugins look`, `add`, `update`, `off`, `remove` | See what a plugin or skill collection holds, and add from it |
| `ramharness skills`, `hooks`, `commands`, `agents`, `plugins`, `permissions` | See what a session in this folder loads |
| `ramharness index build` / `search` | Local hybrid retrieval index |
| `ramharness doctor` | Environment diagnostics |

**Common flags:**
- `--provider`, `--model`;
- `--permission-mode read-only|workspace-write|danger-full-access`;
- `--allow-network`, `--plan`, `--worktree`, `--add-dir`;
- `--fallback`, `--escalate-to`;
- `--computer-use`.

**In `chat`:**
- Enter sends, and steers the agent during a turn;
- Esc interrupts;
- Shift+Tab toggles plan mode;
- `/help` lists the commands.

## Providers

| `--provider` | Key | Default model |
|---|---|---|
| `raminfer` (local) | — | the loaded model |
| `ollama` (local) | — | `qwen3.5:4b` |
| `nim` | `NVIDIA_API_KEY` | `nvidia/nemotron-3.5-super-vl-120b-a12b` |
| `gemini` | `GEMINI_API_KEY` | `gemini-3.5-flash-lite` |
| `openai` | `OPENAI_API_KEY` | `gpt-5.5` |
| `chatgpt` | your ChatGPT plan: `ramharness chatgpt login` | the plan's first model |
| `openrouter` | `OPENROUTER_API_KEY` | `openrouter/auto` |
| `compatible` | `RAMHARNESS_COMPATIBLE_API_KEY` | set `RAMHARNESS_COMPATIBLE_BASE_URL` |

## How it compares

| | ramharness | Claude Code | Codex CLI | Gemini CLI | OpenCode |
|---|---|---|---|---|---|
| Models from many providers, local and cloud | ✅ | Claude | OpenAI first | Gemini | ✅ |
| Fallback, escalation and a summarizer model | ✅ | fallback model | — | — | — |
| Claude Code's skills, hooks and plugins | ✅ | ✅ | — | own format | own format |
| Agent teams | ✅ | ✅ | — | — | — |
| Self-tuning per model (`evolve`) | ✅ | — | — | — | — |
| IDE extension | VS Code | ✅ | ✅ | ✅ | ✅ |

"—" means we found no such feature in that project's public documentation. The full comparison,
with sources and dates, is in [docs/comparison.md](docs/comparison.md).

## Documentation

- [User guide](docs/guide.md): every feature, how it works and how to use it.
- [CLI and protocol reference](docs/cli.md): every flag, the NDJSON schema, exit codes and the
  JSON-RPC methods.
- [Benchmarks](docs/benchmarks.md) against OpenCode and Claude Code on the same model.
- [Comparison](docs/comparison.md) with Claude Code, Codex CLI, Gemini CLI and OpenCode.
- [Server and SDKs](docs/server.md): transports, authentication, multi-client sessions and
  approvals.
- [Decision records](docs/adr/): 54 ADRs explaining each design and how it was tested.
- [Parity audit](docs/parity-audit.md): feature-by-feature status against Claude Code.
- [Sandbox platform matrix](docs/platform-matrix.md) and [crash recovery](docs/recovery.md).
- [Harness Lab](harness/README.md): benchmarks and the `evolve` loop.

## Architecture

```text
 chat / run / serve / SDKs
            │  JSON-RPC
      ram-server ── providers (raminfer, NIM, Gemini, OpenAI, ...) + routing
            │
      ram-core: session actor ── durable event log (replay, recovery)
            │
      ram-agent: the agent loop ── context management, hooks, skills, subagents, MCP, LSP
            │
      ram-tools ── ram-policy (permissions) ── ram-sandbox (MXC, bwrap, Seatbelt)
```

The engine began as a fork of OpenAI's Codex CLI and is now its own code. It is a "seam kernel": each
capability is a definition with providers and consumers, so any part can be swapped. See
[Architecture.md](Architecture.md).

## Status

- **Working and tested:** everything listed above. The test suite has over 1,000 tests.
- **Verified live:** before a feature is marked done, it is also run against real cloud models
  (Gemini, NVIDIA NIM).
- **Not built yet:** see [where others are stronger](docs/comparison.md#where-others-are-stronger-today).
- **Current work:** [PROGRESS.md](PROGRESS.md).

## Contributing

- **Working rules:** [Rules.md](Rules.md) covers testing, commits and secrets.
- **Building:** from `engine/`, name crates explicitly, for example
  `cargo test -p ram-agent -p ram-server`.
- **Planning documents:** [PRD.md](PRD.md), [Phases.md](Phases.md), the specification and the
  research notes in the repository root.

## Code signing policy

Releases are not signed with a certificate yet. Who builds and approves a release, and how to check
a download: [code signing policy](docs/code-signing-policy.md).

## License

Apache-2.0 ([LICENSE](LICENSE)). The engine (`engine/`) began as a fork of OpenAI's Codex CLI, also
Apache-2.0. See [engine/LICENSE](engine/LICENSE) and [engine/NOTICE](engine/NOTICE).
