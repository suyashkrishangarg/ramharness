# ramharness user guide

This guide covers every feature of ramharness: what it does, how it works and how to use it.
For the complete flag and protocol reference, see [cli.md](cli.md). Each feature links to its
decision record (ADR) in [adr/](adr/), which explains the design and how it was tested.

**Contents:**
1. [Install](#1-install)
2. [Models and providers](#2-models-and-providers)
3. [Ways to run it](#3-ways-to-run-it)
4. [The tools the agent uses](#4-the-tools-the-agent-uses)
5. [Safety: sandbox, permissions and network](#5-safety-sandbox-permissions-and-network)
6. [Sessions, logs, recovery and rewind](#6-sessions-logs-recovery-and-rewind)
7. [Context management](#7-context-management)
8. [Working while the agent works](#8-working-while-the-agent-works)
9. [Plan mode and worktrees](#9-plan-mode-and-worktrees)
10. [Subagents and agent teams](#10-subagents-and-agent-teams)
11. [Extending it: instructions, skills, commands, plugins, hooks](#11-extending-it)
12. [MCP servers and connectors](#12-mcp-servers-and-connectors)
13. [Code intelligence and search](#13-code-intelligence-and-search)
14. [Images, the web and the desktop](#14-images-the-web-and-the-desktop)
15. [Background work and schedules](#15-background-work-and-schedules)
16. [Routing between models](#16-routing-between-models)
17. [Measuring and improving the harness](#17-measuring-and-improving-the-harness)
18. [The server and the SDKs](#18-the-server-and-the-sdks)
19. [Settings and files](#19-settings-and-files)

---

## 1. Install

**From a release (Windows 10/11 x64).** Download and run
[ramharness-setup-x64.exe](https://github.com/suyashkrishangarg/ramharness/releases/latest/download/ramharness-setup-x64.exe). It installs the desktop app and the `ramharness`
command together, for your user only, and adds `ramharness` to your PATH. Then it installs the
tools ramharness works with, skipping any you have: Node.js (when npm is missing) and trail. A step that fails is logged in
`%LOCALAPPDATA%\ramharness\setup-deps.log` and does not stop the install; run
`setup-deps.ps1` from the install folder to try again. Uninstall from Windows Settings → Apps.

**CLI only (servers, CI).** The script checks the download's SHA-256, adds ramharness to your
user PATH and runs the same setup of Node.js and trail (`-NoDependencies` skips it):

```powershell
gh release download --repo suyashkrishangarg/ramharness --pattern install.ps1 --dir $env:TEMP --clobber
powershell -NoProfile -ExecutionPolicy Bypass -File "$env:TEMP\install.ps1"   # -Version v0.3.2, -InstallDir, -NoPath, -NoDependencies
```

**Linux and macOS (x64 and arm64), the command.** Releases from v0.3.2 carry a tarball per platform.
`install.sh` picks yours, checks its SHA-256 and puts `ramharness` in `~/.local/bin`:

```sh
gh release download --repo suyashkrishangarg/ramharness --pattern install.sh && bash install.sh   # --version v0.3.2, --dir
```

On Linux the sandbox needs Bubblewrap (`sudo apt install bubblewrap slirp4netns`).

**The desktop app on a Mac (macOS 13 or newer, from v0.4.1).** Open `ramharness-macos-arm64.pkg`
(Apple silicon) or `ramharness-macos-x64.pkg` (Intel) from the release. It puts the app in
Applications and `ramharness` in `/usr/local/bin`, then sets up trail (when Node.js is there) in
the background (`~/Library/Logs/ramharness-setup.log`). Apple has not checked it, so macOS
stops a copy downloaded with a browser the first time: open it once, then choose **Open Anyway** in
System Settings → Privacy & Security. Closing the window leaves the app in the Dock; ⌘Q ends it.

**The desktop app on Linux (x64 and arm64, from v0.4.1).** Use the `.deb` on Ubuntu 22.04, Debian 12
or newer, the `.rpm` on Fedora, or the AppImage elsewhere. The packages bring the app, the command
and Bubblewrap; the AppImage is the app alone. API keys go to the desktop's keyring (GNOME Keyring or
KWallet). The tray icon needs a desktop that shows tray icons, and the quick question's keys work on
X11 only.

**Both, from a terminal:** `bash install.sh --app` picks the right files, checks them and installs.

**Updating.** From v0.3.3 each part keeps itself current (ADR 0055):

- The desktop app checks a few seconds after it starts, downloads a newer release in the
  background, and shows "Version X is ready" with **Restart to update** in the sidebar. It never
  restarts while a turn is running. Settings → About has **Check for updates**.
- The CLI: `ramharness update` downloads the newest release for your platform, checks its SHA-256
  and replaces itself; `ramharness update --check` only says whether one is out. `ramharness chat`
  mentions a newer release once a day (`RAMHARNESS_NO_UPDATE_CHECK=1` turns that off). The copy
  installed with the desktop app is updated by the app.
- The VS Code extension checks once a day and offers to install the new `.vsix`
  (`ramharness.checkForUpdates`; or run "ramharness: Check for Updates").

Users of v0.3.2 and earlier download the new release by hand once.

**Making a release (maintainers).** Set one version in `engine/Cargo.toml`,
`desktop/src-tauri/tauri.conf.json`, `desktop/package.json` and `ide/vscode/package.json`, commit,
then push a matching tag: `git tag v0.4.1 && git push origin v0.4.1`. The `release` workflow
builds the installer, the CLI zip and the VS Code extension with `scripts/release-assets.ps1`,
the Linux and macOS tarballs with `scripts/package-release.sh`, and checksums over all of them,
and publishes them as the latest release. To try it without
publishing, run that script locally (files land in `dist/release/`) or start the workflow with
`gh workflow run release -f tag=v0.4.1 -f dry_run=true`. The release needs the updater's signing
key as two repository secrets; see [release.md](release.md).

**From source.** ramharness is built from source with Rust 1.99.1, which `engine/rust-toolchain.toml` selects
for you. On Windows you also need the MSVC build tools.

```powershell
git clone https://github.com/suyashkrishangarg/ramharness.git
cd ramharness/engine
cargo build --release -p ramharness-cli
# the binary: engine/target/release/ramharness(.exe)
```

Check the install:

```powershell
ramharness doctor
```

`doctor` reports:
- the host, and the sandbox backends it found;
- the shells it can use;
- where sessions are stored;
- whether your provider's key is set. It never prints the key itself.

## 2. Models and providers

ramharness talks to any model behind an OpenAI-compatible Chat Completions API. Choose one with
`--provider` and, optionally, `--model`.

| Provider | Key variable | Default model | Notes |
|---|---|---|---|
| `raminfer` | none | the loaded model | The default local engine (`raminfer serve`, `127.0.0.1:8080`) |
| `ollama` | none | `qwen3.5:4b` | Local, `127.0.0.1:11434` |
| `nim` | `NVIDIA_API_KEY` | `nvidia/nemotron-3.5-super-vl-120b-a12b` | NVIDIA NIM |
| `gemini` | `GEMINI_API_KEY` | `gemini-3.5-flash-lite` | Google's OpenAI-compatible endpoint |
| `openai` | `OPENAI_API_KEY` | `gpt-5.5` | |
| `chatgpt` | none: sign in | the plan's first model | Your ChatGPT plan pays (below) |
| `openrouter` | `OPENROUTER_API_KEY` | `openrouter/auto` | Hundreds of models through one key |
| `compatible` | `RAMHARNESS_COMPATIBLE_API_KEY` | `default` | Any other compatible server: set `RAMHARNESS_COMPATIBLE_BASE_URL` |
| your own | `RAMHARNESS_<NAME>_API_KEY` | any | `ramharness providers add NAME --url URL` (docs/cli.md) |

Each provider's address can be changed with `RAMHARNESS_<NAME>_BASE_URL`, for example
`RAMHARNESS_RAMINFER_BASE_URL`.

```powershell
ramharness keys add gemini      # asks for the key; nvidia, openai and openrouter work the same way
ramharness chat --provider gemini --model gemini-3.5-flash-lite
```

A saved key is kept in this computer's credential store, and the terminal, the app and VS Code all
use it. The variable in the table wins when it is set, for scripts and CI. Keys are never written to
a session log. A key is tried before it is saved, without using up anything; one that the provider
refuses is not kept. With several keys for one provider, the next takes over when one hits its limit or is
refused.

**Your ChatGPT plan** (Plus or Pro). Sign in once, and ChatGPT's models use the plan you already pay for:

```powershell
ramharness chatgpt login
ramharness chat --provider chatgpt
```

In the app it is **Continue with ChatGPT** under Settings, Providers. The sign-in is kept on this
computer, out of the model's reach. See and limit what ramharness may use in
[ChatGPT's settings](https://chatgpt.com/settings/usage). `ramharness chatgpt logout` signs out here
and at OpenAI. Of the model settings, effort, verbosity and parallel tools apply; OpenAI does not take
the others on a plan ([ADR 0062](adr/0062-chatgpt-plan.md)).

Claude and Google plans cannot be used this way: those companies do not allow other apps to sign in
with them. Use an API key for their models.

**Agent profiles** (`--profile`):
- `standard` (the default) gives the full tool set.
- `minimal` gives one shell tool, which suits small local models.
- `chat` gives no tools.

## 3. Ways to run it

### The terminal UI: `ramharness chat`

```powershell
ramharness chat --provider gemini --permission-mode workspace-write
```

An interactive session with streaming replies, a status line and Claude Code's keys
(ADR 0044):

| Key | Action |
|---|---|
| Enter | send; during a turn, steer the running turn (see §8) |
| Shift+Enter, Ctrl+J | new line |
| Esc | interrupt the turn |
| Up, Down | input history, kept per workspace |
| Shift+Tab | toggle plan mode |
| Alt+V, Ctrl+V | paste an image from the clipboard |
| Shift+Down, Shift+Up | view a teammate (agent teams) |
| Ctrl+D | exit |

**Slash commands:**
- `/model provider:model`, `/mode`, `/plan`;
- `/cost`, `/context`, `/status`;
- `/export [file]`, `/add-dir <path>`, `/clear`, `/compact [focus]`;
- `/goal <task>`: work until it is really done (§15);
- `/init`, `/review`, `/help`, `/exit`;
- your own commands (§11).

A scheduled prompt (§15) that fires while `chat` is open is shown as its own turn, marked
`◷ [scheduled job-N]`; what you type meanwhile waits until it ends.

A `statusLine` command in settings replaces the status line. On exit, `chat` prints the command
that resumes the session.

The word `chat` can be left out: `ramharness "fix the tests"` starts with that message, and `ramharness -c` goes on with the last
chat in this folder. In a script or a pipe the same lines do the task and end, like `run`.

### One prompt: `ramharness run`

```powershell
ramharness run "fix the failing test in src/parser.rs" --provider nim
ramharness run "and add a test for empty input" --continue      # the same session
ramharness run "summarize the repo" --json > events.ndjson      # NDJSON stream
```

`--json` prints one JSON object per line: a `session` line, the `event` lines, and a final
`result` line. The exit codes are stable (0 success, 3 policy denied, 4 cancelled, 6 provider
unavailable; full list in [cli.md](cli.md#exit-codes)). `exec` is the same as `run`, with Codex
CLI's flag names, for scripts written for Codex.

### The desktop app

The installer's app (Windows) is a client of the same engine: it runs `ramharness serve --stdio`
per project. It has projects and chats, tool steps with their diffs, approvals and questions,
plan mode, rewind to before a turn, a panel with the project's files, changes and tasks,
generative UI, and every engine setting (Settings → New chats: mode, network, computer use,
browser, checkpoints). See [desktop/README.md](../desktop/README.md).

### VS Code

The extension in [ide/vscode](../ide/vscode/README.md) adds a ramharness chat to the activity
bar. Enter sends, and steers the agent while it works. The message box holds the model, what the
agent may do and the open file or selection that goes along; `/` lists commands and skills, `@`
lists files. Tool calls show as lines you can expand, and an edit or write opens in VS Code's
diff view. When the agent needs a yes, a card in the chat asks: allow once, allow in this chat,
or deny. The clock button goes back to earlier chats in the folder. **Undo changes** on a turn
puts its files back as they were before it (`session/rewind`, §6); commands the turn ran are not
undone. Install the `.vsix` from the release with
`code --install-extension ramharness-<version>.vsix`. The extension runs
`ramharness serve --stdio` for you.

### A server: `ramharness serve`

`serve` hosts the JSON-RPC control plane for editors, web apps and scripts. See §18.

## 4. The tools the agent uses

| Tool | What it does |
|---|---|
| `read`, `write`, `edit`, `apply_patch` | Read files, write new ones, edit with exact-match replacement, apply multi-file patches transactionally. `write` refuses to overwrite a file the agent has not read (ADR 0033) |
| `glob`, `grep`, `list_dir` | Find files and text |
| `bash`, `pwsh` | Run commands in the sandbox. Options: `run_in_background`, `monitor`, `interactive` |
| `job_output`, `job_stop`, `job_input` | Read, stop and type into background commands |
| `notebook_edit` | Edit Jupyter notebook cells (ADR 0035) |
| `todo_write` | Keep a visible task list |
| `task`, `send_message` | Start a subagent, or continue a finished one (ADR 0020) |
| `skill` | Load a skill's instructions |
| `ask_user` | Ask you a question with options (ADR 0034) |
| `web_fetch`, `web_search` | Read a page, or only the passages that hold a phrase (`find`); search the web (§5, The network) |
| `view_image` | Look at an image file (vision models) |
| `computer` | Screenshots, mouse and keyboard (`--computer-use`) |
| `lsp` | Go to definition, references, hover, symbols, diagnostics |
| `memory` | Save and read notes kept between sessions |
| `forget` | Clear old tool outputs, keeping a note (§7) |
| `enter_worktree`, `exit_worktree` | Move the session into a git worktree and back |
| `exit_plan_mode` | Present a plan for approval |
| `cron_create`, `cron_list`, `cron_delete` | Scheduled prompts (in `serve`) |
| `list_mcp_resources`, `read_mcp_resource`, MCP tools | Tools from MCP servers |
| `run_program` | A short JavaScript program that calls several MCP tools; offered when two or more are connected. Each call asks and obeys your rules like a direct one |
| `tool_search` | Load a deferred tool |

**Deferred tools.** Rarely used tools are not described in the prompt until the model asks for
them with `tool_search`. This keeps the prompt short and cache-friendly (ADR 0030). The deferred
built-ins are `web_fetch`, `web_search`, `todo_write`, `forget`, `notebook_edit`, `memory` and
`lsp`. MCP tools are deferred when their descriptions would take more than 10% of the context
window.

You can narrow the tool set with `--allowed-tools` and `--disallowed-tools`, which use Claude
Code's syntax: `--disallowed-tools "Bash(rm:*)"`.

## 5. Safety: sandbox, permissions and network

### The sandbox

On Windows 11, Linux and macOS, every shell command runs in an operating-system sandbox, except in full access mode. The sandbox lets a command write only
inside the workspace (and folders added with `--add-dir`), and it has no network unless you allow
it.

| Platform | Sandbox |
|---|---|
| Windows 11 | MXC ProcessContainer |
| Windows 10 | None yet: commands run with your own rights |
| Linux | bubblewrap |
| macOS | Seatbelt |

`ramharness doctor` shows which one is in use. On Windows 10, or on Linux without bubblewrap,
`selected` is `local`: commands are not confined. There, use `--permission-mode` to be asked
first, or set `RAMHARNESS_REQUIRE_SANDBOX=1` to refuse to run without a sandbox.

Commands can read, not change, the developer tools on your `PATH` (Python, Node.js, Git, Rust, Go,
Java and others), so the agent can build and test. That includes the Python installation behind a
virtual environment, on `PATH` or in the project's `.venv` or `venv` folder, rustup's toolchains, and programs you
installed with winget that are on `PATH`, such as ffmpeg.
`RAMHARNESS_SANDBOX_TOOLCHAINS=0` turns this off.

When the sandbox blocks something, the model gets a structured explanation with a remedy instead
of a bare error ([platform-matrix.md](platform-matrix.md), ADR 0007). Protected paths stay
protected even inside the workspace: git internals, `.env` files, and shell startup files.

### Permission modes

`--permission-mode` adds a policy above the sandbox (ADR 0010):

| Mode | Behavior |
|---|---|
| `read-only` | Reads run; changes and commands are asked about |
| `workspace-write` | Changes inside the workspace run; the rest is asked about |
| `danger-full-access` | Everything runs, outside the sandbox: any file on the computer, any command as you, and the internet. Only your own `deny` and `ask` rules, a managed policy and plan mode still hold ([ADR 0061](adr/0061-full-access.md)) |

Without a mode, the sandbox is the only boundary. A call the policy marks "ask" is asked about:
- in `chat`, on the screen;
- in `run`, on the terminal;
- in `serve`, by the connected client.

With nobody to answer, the call is denied.

### Permission rules

Claude Code's `permissions` block works as written in `.ramharness/settings.json` and
`settings.local.json`, in your home folder and in the workspace:

```json
{"permissions": {"allow": ["Bash(cargo test:*)", "Read(src/**)", "WebFetch(domain:docs.rs)", "mcp__github"],
                 "ask":   ["Bash(git push:*)"],
                 "deny":  ["Read(./.env)", "mcp__github__delete_repo"],
                 "defaultMode": "acceptEdits"}}
```

Deny wins over ask, and ask wins over allow. `mcp__github` names every tool of that MCP server.
`WebFetch(domain:docs.rs)` names one host, and `domain:*.python.org` its subdomains.
`defaultMode` (`default`, `acceptEdits`, `plan`) is the mode a session starts in when you pass
no `--permission-mode` or `--plan`. `bypassPermissions` is refused, so full access only comes
from the command line (ADR 0050). `ramharness permissions` lists the rules a session
in this folder applies.

### The network

The agent may always search the web, and open the pages a search found, without asking. Any other page
is asked about, and commands have no network, unless you pass `--allow-network`. To be asked about
searches too, or to stop them, add `"ask": ["WebSearch"]` or `"deny": ["WebSearch"]` to your
permissions (ADR 0066). Fetched pages and search results are wrapped as untrusted content,
so the model treats them as data, not instructions (ADR 0026).

A site you name in your own message (`bikes.example.com`, or a shop such as Amazon or OLX by name) is opened without a
question too. A yes to reading one page covers reading the rest of that site in the chat. You are still
asked before the agent orders or pays, and, outside full access, before it presses a button that sends or deletes.

### Workspace trust

Starting ramharness in a folder is the decision to trust it. Its settings, hooks, MCP servers
and language servers then load, as in Claude Code. Two things are never read from a workspace:
- the routing file, which comes only from your home folder, so a cloned repository cannot
  choose where your code is sent;
- your provider keys, which come only from the environment.

## 6. Sessions, logs, recovery and rewind

- **Sessions are durable.** Each session is an append-only event log under
  `~/.ramharness/ram-events` (or `RAMHARNESS_HOME`). Every model call, tool call, tool result
  and context change is written before the next thing runs (ADR 0005, 0006).
- **Resume.** `run --resume --session-id ID`, `run --continue` (the last session in this
  folder), or `session/resume` over the server.
- **Replay.** `ramharness log ID --full` shows exactly what the model saw at each step.
  `ramharness sessions` lists recent sessions.
- **Crash recovery.** After a hard kill, the next resume does the following (ADR 0009,
  [recovery.md](recovery.md)):
  - repairs the log;
  - marks the interrupted turn and tools;
  - stops processes left behind;
  - tells the model what happened.

  It never runs a turn or a tool twice.
- **Checkpoints and rewind.** Before a turn first changes a file, the workspace is snapshotted
  into a store of its own; git is not needed. `ramharness rewind --session-id ID` shows what it would restore, and
  `--yes` restores it. It also lists the shell commands it cannot undo (ADR 0011).
  `--no-checkpoints` turns snapshots off. A session a server holds open is rewound over
  JSON-RPC with `session/rewind` (between turns); the desktop app and the VS Code extension use
  it for their undo, and the model is told on its next turn.

## 7. Context management

A long task fills the model's context window. ramharness manages it in layers, from cheapest to
most drastic (ADR 0012, 0016):

1. **A cache-stable prompt.** The system prompt, tool list and instructions are laid out so
   their bytes do not change between steps, and the provider's prompt cache keeps working
   (ADR 0031). A short workspace snapshot in the prompt saves the model's first exploring steps.
   In a Gemini test it took 33% fewer steps (ADR 0043).
2. **Long outputs go to a file.** Of a very long output the agent sees the start and the end. All of
   it is kept in a file under `~/.ramharness/outputs` for seven days, which the agent searches or reads
   instead of running the command again. A session reads only its own project's outputs.
3. **The agent clears what it no longer needs.** The `forget` tool clears the outputs of earlier
   steps and keeps a `note` with what still matters, such as paths, line numbers or values. The
   note stays in the conversation.
4. **Automatic clearing.** Past a share of the window, or once 15,000 tokens of old tool outputs lie
   behind the newest 20,000, the harness itself replaces the old ones with short stubs; the newest stay. It clears only when that frees a real share of the window, so the
   prompt cache is not broken for little gain.
5. **Compaction.** Near the limit, the conversation is summarized and the summary replaces it.
   When the provider still has the conversation in its cache, the summary is asked for at the end of
   it, so it is written from everything and costs little.
   The user's constraints are carried into the summary. `/compact [focus]` does this on demand;
   `--summarizer ROUTE` uses a cheaper model for it.

Every reduction is logged, so a resume rebuilds the same conversation. `/context` shows how full
the window is.

**Memory between sessions:**
- `AGENTS.md` and `CLAUDE.md` files are read from the project and the home folder. One in a
  subfolder is read when the agent first reads a file there.
- Auto memory keeps per-project notes the agent writes with the `memory` tool (ADR 0036).
  `RAMHARNESS_AUTO_MEMORY=0` turns auto memory off.

## 8. Working while the agent works

- **Steer.** In `chat`, press Enter during a turn and the agent reads your message at its next
  step, without stopping. If the message arrives during the agent's final answer, the turn goes
  on so it can be answered. A message the turn could not take is sent as the next prompt, so
  nothing is lost. Over the server, use `session/steer` (ADR 0049).
- **Interrupt.** Esc (or `session/cancel`) stops the turn. Work done so far stays in the log.
- **Queue.** A slash command typed during a turn runs after it.
- **Answer questions.** The agent can ask you multiple-choice questions with `ask_user`.

## 9. Plan mode and worktrees

- **Plan mode.** `--plan`, Shift+Tab in `chat`, or `session/mode`. The agent reads and plans
  but changes nothing. When it is ready, it calls `exit_plan_mode` and you approve the plan
  before it acts (ADR 0029).
- **A worktree for the whole run.** `run --worktree [NAME]` works in a new git worktree on
  branch `ramharness/NAME`. An unchanged worktree is removed at the end; a changed one is kept
  (ADR 0023).
- **Moving during a session.** The agent can call `enter_worktree` to move itself into a new
  worktree mid-session. It calls `exit_worktree` to come back, keeping or removing the worktree.
  Removal refuses while there are uncommitted changes, unless told to discard them. A resumed
  session opens in its worktree again (ADR 0047).
- **More folders.** `--add-dir DIR` or `/add-dir` lets the agent read and write another folder
  (ADR 0045).

## 10. Subagents and agent teams

- **Subagents.** The `task` tool starts a subagent with its own context for a focused job:
  searching, reviewing or a side task. It returns a summary. `send_message` continues a finished
  subagent (ADR 0020).
- **Custom agents.** Markdown files in `.claude/agents/` or `.ramharness/agents/` define agent
  types with their own prompt, tools and model. `disallowedTools` takes tools away. The `model:` line can name a route from the
  routing file. `ramharness agents` lists them.
- **Agent teams.** With `RAMHARNESS_AGENT_TEAMS=1`, the lead agent can start teammates that work
  in parallel. They share a task list (`task_create`, `task_list`, `task_update`) and message
  each other. In `chat`, a team line shows who is working. Shift+Down shows a teammate's
  activity, and what you type goes to that teammate (ADR 0046).

## 11. Extending it

ramharness reads Claude Code's formats, so most projects set up for Claude Code work without changes.
Fields we do not read yet are listed in [claude-code-study.md](claude-code-study.md).

| What | Where | Listed by |
|---|---|---|
| Instructions | `AGENTS.md`, `CLAUDE.md` | — |
| Skills | `.claude/skills/`, `.ramharness/skills/`, plugins | `ramharness skills` |
| Slash commands | `.claude/commands/*.md`, `.ramharness/commands/*.md` | `ramharness commands` |
| Output styles | `.claude/output-styles/`, plugins | `ramharness output-styles` |
| Hooks | `hooks` in settings files, plugins | `ramharness hooks` |
| Plugins | `--plugin-dir`, `~/.ramharness/plugins`, Claude Code installs | `ramharness plugins` |
| Custom agents | `.claude/agents/` | `ramharness agents` |

- **Skills** are folders with a `SKILL.md`. The model sees their names and loads one when it
  needs it (ADR 0018). You can start one yourself with `/name words`; `$ARGUMENTS` in its text takes
  the words. `disable-model-invocation: true` leaves that to you alone. Four document skills are built in: Word (`docx`), Excel (`xlsx`),
  PowerPoint (`pptx`) and PDF (`pdf`). They need no extra packages (ADR 0041).
- **Slash commands** are prompt templates. `$ARGUMENTS` and `$1`–`$9` take the text after the
  name, and `` !`command` `` lines run a command and insert its output.
- **Output styles** change how the agent works and replies. The built-in styles are `default`,
  `explanatory` and `learning` (ADR 0037).
- **Hooks** run your code at 34 points in a session (ADR 0021):
  - the events include before and after a tool call, when a prompt is submitted, when the turn
    stops, around compaction, and around subagents, worktrees, model switches and permission
    requests;
  - handlers can be shell commands, HTTP calls, a prompt to a model, an agent, or an MCP tool;
  - a hook can allow, deny or ask about a tool call, change its input, add context, or keep the
    turn going.
- **Plugins** bundle skills, commands, agents, hooks, MCP servers, language servers, monitors and
  output styles, with user settings (ADR 0032). `ramharness plugins look SOURCE` shows what a Git
  repository or folder offers and what is inside; `plugins add` adds it. The desktop app does the
  same under Plugins in the sidebar.

## 12. MCP servers and connectors

- **Adding servers.** Over stdio, `ramharness mcp add NAME -- COMMAND ARGS`. Over HTTP,
  `ramharness mcp add NAME --url URL`. Write secrets as `${ENV_VAR}` so they are never stored.
- **Signing in.** `ramharness mcp login NAME` signs in to a server that uses OAuth. Tokens are
  refreshed automatically (ADR 0019).
- **Resources and elicitation.** Servers' resources are readable, and a server can ask you for
  input through elicitation.
- **Connectors.** `ramharness connectors` lists well-known servers you can add by name (ADR
  0042): GitHub, Notion, Linear, Sentry, Hugging Face, Context7, Playwright (a real browser),
  filesystem, memory, fetch and git.

  ```powershell
  ramharness connectors add playwright
  ```

## 13. Code intelligence and search

- **Language servers.** Declare them in `.lsp.json` (Claude Code's format) or in plugins. The
  `lsp` tool gives:
  - definitions, implementations and references;
  - hover;
  - document and workspace symbols;
  - call hierarchies;
  - diagnostics.

  After every edit, the new errors and warnings for the changed files are added to the tool's
  result, so the agent sees what it broke (ADR 0038).
- **Local retrieval index.** `ramharness index build` indexes the workspace for hybrid keyword
  and vector search. `index search QUERY` returns cited results ([rag.md](rag.md), ADR 0013).
- **File mentions.** `@path` in a prompt attaches a file, as text or as an image.

## 14. Images, the web and the desktop

- **Images.** Vision models get `view_image` to look at PNG, JPEG, GIF or WebP files
  (`--vision` forces it on). In `chat`, paste an image with Alt+V, and `session/prompt` accepts
  images (ADR 0028).
- **The web.** `web_fetch` reads a page as clean text, in parts for long pages. `web_search`
  searches without a key (Exa, then DuckDuckGo). A key for TinyFish, Jina, Tavily or Firecrawl adds
  a service to ask when those fail: `ramharness keys add tinyfish`. You can also use only Brave, only
  your own SearXNG, or an order of your own ([cli.md](cli.md)). Pages that need JavaScript are read
  with Jina Reader. When they may run: §5, The network.
- **A browser.** Ask for something on a live site, such as the cheapest flight on a date or a kettle
  with good ratings. ramharness opens the Chrome, Edge, Brave or Chromium you have in a window of its own,
  reads, clicks and types there. It asks once for each site, and always before it orders or pays. You
  type passwords and cards yourself in that window; a sign-in lasts. Turn it off in Settings →
  Permissions or with `RAMHARNESS_BROWSER=off` (ADR 0087).
- **The desktop.** `--computer-use` gives vision models the `computer` tool: screenshots, clicks,
  typing, keys, scrolling and dragging on the real desktop. It runs outside the sandbox, so each
  call goes through the permission policy and is asked about unless a mode or rule allows it.
  It works on Windows, on a Mac (allow ramharness, or your terminal, under Screen Recording and
  Accessibility in System Settings → Privacy & Security) and on Linux with
  X11 or Wayland. On GNOME and KDE with Wayland the desktop asks you first: turn on "Allow Remote
  Interaction", pick all screens and choose Share; GNOME asks once more about screenshots. Letters that are
  not on your keyboard may be left out there (ADR 0048).

## 15. Background work and schedules

- **Work until it is done.** `/goal TASK` goes on after the first "done": a second look compares the files with what you asked,
  and what is missing goes back to the agent. Add a test that has to pass and a time limit (24 hours unless you say otherwise):

  ```powershell
  ramharness run "port the parser to Rust" --check "cargo test" --for 8h
  ramharness run "write the manual" --until "every command has an example that was run"
  ```

  In `chat` and in the app, type `/goal --check "cargo test" --for 8h port the parser to Rust`. A provider that is away is waited for, Esc
  stops the work, and a message you send meanwhile steers it. The last line says `[goal] Done:` or `[goal] Not finished:` and why (ADR 0086).
- **Background commands.** `bash` and `pwsh` with `run_in_background: true` return at once.
  `job_output` reads the output, and `job_stop` stops the command (ADR 0022).
  With `interactive: true` the command's input stays open and `job_input` types into it, for a program that asks
  questions. What is typed is checked like a command (ADR 0069).
- **Commands that take too long** are not stopped. After `timeout_ms` (two minutes by default) a command
  goes on in the background until it ends or is stopped, and the agent works on or waits for it.
- **Live output.** With `monitor: true`, the command's new output lines reach the agent before
  each step, so it can react to a dev server or a test watcher as it runs.
- **Plugin monitors.** Plugins can stream such output as well (ADR 0039).
- **Scheduled prompts.** In `serve`, the agent can schedule prompts with `cron_create`, for
  example "check the deploy every 10 minutes". Schedules are kept across restarts (ADR 0040).

## 16. Routing between models

- `--fallback ROUTE` (repeatable): the model to try when the one before it fails, for example
  on a rate limit or an outage.
- `--escalate-to ROUTE`: a stronger model the turn moves to after 3 failed tool calls or 12
  steps.
- `--summarizer ROUTE`: a cheaper model for compaction summaries.
- `/model provider:model` in `chat` switches the model mid-session. `/set NAME VALUE` (or `--set
  NAME=VALUE`) changes any setting the model takes; `ramharness models --json` lists them.

A route is `provider` or `provider:model`. A routing file, `~/.ramharness/routing.json`, sets
all of these once (ADR 0025):
- it can give each model its own variant;
- it can map names such as `haiku` or `opus` that custom agents use to real routes.

The `[tokens]` line and `usage_by_model` show what each model cost in a routed turn.

```json
{
  "schema": "ramharness.routing.v1",
  "default": "gemini:gemini-3.5-flash-lite",
  "fallbacks": ["nim:qwen/qwen4-35b-a3b", "openrouter"],
  "summarizer": "raminfer",
  "escalate_to": "nim:nvidia/nemotron-3.5-super-vl-120b-a12b"
}
```

## 17. Measuring and improving the harness

- **Variants.** A variant is a JSON file that changes the harness without code:
  - extra rules and lessons in the prompt;
  - new tool descriptions;
  - disabled tools;
  - the step limit and context thresholds.

  Use one with `--variant FILE`, and check it with `ramharness variant-check FILE`
  (ADR 0024).
- **The Harness Lab** ([harness/README.md](../harness/README.md)) runs fixed task suites through
  ramharness, Codex and Claude Code. It verifies each result with hidden tests and writes a
  report.
- **`evolve`** improves a variant in a loop. It runs the suite, studies the failures, writes a
  new variant, and keeps it only when the score goes up. This is how the harness tunes itself for
  each model.

## 18. The server and the SDKs

`ramharness serve` speaks JSON-RPC 2.0 over several transports:
- stdio (the default);
- a Unix socket or Windows named pipe (`--uds`);
- TCP (`--tcp`);
- HTTP with server-sent events, and WebSocket (`--http`).

On a network transport, set `--auth-token` (or `RAMHARNESS_AUTH_TOKEN`) so that clients must
present the token ([server.md](server.md)).

**The main methods:**
- `session/start`, `session/resume`, `session/prompt` (streams `event` notifications),
  `session/steer`, `session/cancel`, `session/mode`, `session/events`, `session/rewind` and
  `session/end`;
- `team/list` and `team/message`;
- approvals (`approval/resolve`, first answer wins when several clients are attached);
- questions (`ask/question`) and MCP sign-in.

The full table is in [cli.md](cli.md#json-rpc-control-plane).

Several clients can attach to one session and all see its events.

**SDKs:**
- Python, in [`sdk/python`](../sdk/python);
- TypeScript, in [`sdk/typescript`](../sdk/typescript).

Their types are generated from the protocol schema.

## 19. Settings and files

| Path | What |
|---|---|
| `~/.ramharness/settings.json`, `.ramharness/settings.json`, `settings.local.json` | Settings, permissions, hooks, `outputStyle`, `statusLine`. `outputStyle` is also read from `.claude/settings.json` |
| `~/.ramharness/mcp.json` | MCP servers |
| `~/.ramharness/routing.json` | Routing |
| `~/.ramharness/plugins/` | Plugins |
| `~/.ramharness/projects/<key>/memory` | Auto memory |
| `~/.ramharness/outputs/<key>/` | Long outputs, whole, for seven days |
| `~/.ramharness/ram-events/` | Session logs, checkpoints, worktrees |
| `.lsp.json` | Language servers |

| Variable | Effect |
|---|---|
| `RAMHARNESS_HOME` | Base folder (default `~/.ramharness`) |
| `RAMHARNESS_USER_HOME` | Home folder to read user settings from |
| `RAMHARNESS_AGENT_TEAMS=1` | Turn on agent teams |
| `RAMHARNESS_AUTO_MEMORY=0` | Turn off auto memory |
| `<PROVIDER>_API_KEY`, `RAMHARNESS_<PROVIDER>_BASE_URL` | Provider keys and addresses (§2) |
