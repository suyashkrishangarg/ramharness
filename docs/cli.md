# ramharness CLI and daemon

`ramharness` is the headless entry point to the ramharness. Every command runs on
one engine:

| Path | Commands | Runtime |
| --- | --- | --- |
| Control plane | `run`, `exec`, `chat`, `serve`, `sessions`, `log`, `doctor`, `version` | `ram-core` session actor behind `ram-server` |

Everything below describes the control plane. `chat` is the interactive terminal UI; the rest
are headless. The [user guide](guide.md) explains each feature.

Build the binary from `engine/`:

```powershell
cargo build -p ramharness-cli --offline
# engine/target/debug/ramharness.exe
```

## Quick start

```powershell
# One prompt, streamed as NDJSON.
ramharness run "say hello" --json --session-id demo

# Continue the same durable session.
ramharness run "say it again" --json --session-id demo --resume

# Text output (the default) prints only the reply.
ramharness run "say hello"

# Offline provider: deterministic, no key, no network.
ramharness run "hello" --provider echo

# NIM through the OpenAI-compatible Chat Completions wire.
$env:NVIDIA_API_KEY = "..."
ramharness run "hello" --provider nim --model nvidia/nemotron-3.5-lightning-30b-a3b
```

Sessions live under `%RAMHARNESS_HOME%\ram-events` (`~/.ramharness/ram-events` when
`RAMHARNESS_HOME` is unset). Pass `--root <dir>` to use another directory.

## Commands

### `ramharness run <PROMPT>`

Starts or resumes one session, submits one prompt, streams its events and ends
the session.

| Flag | Meaning |
| --- | --- |
| `--json` | one JSON object per line (NDJSON); see the schema below |
| `--session-id <ID>` | session id; generated as a UUID when absent |
| `--resume` | resume `--session-id` instead of starting it; requires the id |
| `--continue` | resume the last session `run` used in this workspace (kept in `<root>/recent-sessions.json`; worktree runs are not recorded) |
| `--provider <NAME>` | `raminfer`, `nim`, `openai`, `chatgpt`, `openrouter`, `gemini`, `ollama`, `compatible` or one you added; `echo` repeats the prompt, for scripts and tests. Default: the routing file's `default`, else the first provider with a key or a sign-in (see the [guide](guide.md#2-models-and-providers)) |
| `--model <ID>` | model override for the provider |
| `--set NAME=VALUE` | a model setting, repeatable: `--set temperature=0.3 --set effort=low` (ADR 0056) |
| `--root <DIR>` | session root |
| `--workspace <DIR>` | workspace recorded in diagnostics; defaults to the current directory |
| `--variant <FILE>` | harness variant to apply (ADR 0024; see `exec` below) |
| `--plan` | plan mode: read, then reply with a plan; nothing is changed (ADR 0029) |
| `--allow-network` | let shell commands use the network and `web_fetch` open any page (ADR 0026). Searching, and pages a search found, need no switch (ADR 0066) |
| `--computer-use` | offer the `computer` tool to a model that sees images: screenshots, mouse and keyboard on this desktop, outside the sandbox. On a Mac, allow ramharness (or your terminal) under Screen Recording and Accessibility in System Settings. On Linux it works with X11 and Wayland; GNOME and KDE ask you first on Wayland. Each call goes through the permission policy (ADR 0048) |
| `--plugin-dir DIR` | load the Claude Code plugin in DIR for this run (any command; repeatable; ADR 0032) |
| `--vision` | offer `view_image` to any model (ADR 0028); without it a model nobody knows about is asked once whether it sees (ADR 0092) |
| `--add-dir DIR` | also read and write DIR besides the workspace; its git internals, `.env` and startup files stay protected; repeatable (ADR 0045) |
| `--allowed-tools ENTRIES` | allow rules for this run, in settings syntax (`Read,Bash(git log:*)`); repeatable |
| `--disallowed-tools ENTRIES` | a bare name (`Bash`, `apply_patch`, `web_fetch`) leaves the tool out and denies it; `Bash(rm:*)` denies matching calls; repeatable |
| `--append-system-prompt TEXT` | text added to the end of the system prompt |
| `--max-steps N` | most model calls in one turn (1 to 10,000; 2,000 unless set) |

`--resume` reopens the durable log, rebuilds the conversation from
`turn.started`/`turn.completed` pairs and records `session.resumed` instead of
`session.started`. Turn numbering continues across the resume. If the previous
run ended uncleanly, resume repairs the log, reaps orphaned tool processes and
starts idle with a system notice; see [Crash recovery](#crash-recovery).

### `ramharness chat [PROMPT]`

An interactive terminal session (ADR 0044; keys, commands and layout are in Design.md). It
takes the same options as `run`, except `--json` and `--worktree`, and the prompt is optional.

- **Keys:**
  - Enter sends; Shift+Enter or Ctrl+J adds a line;
  - Esc interrupts a turn;
  - Enter during a turn steers it: the agent reads the message at its next step (ADR 0049). A
    slash command, or a message the turn ended before reading, is queued for when it ends;
  - Up and Down walk the history, which is kept per workspace across sessions, and Ctrl+R
    searches it;
  - `@` picks a file from the workspace, and Tab completes a command or a path;
  - Shift+Tab toggles plan mode;
  - Alt+V (or Ctrl+V) pastes the clipboard's image as `[Image #N]`, and a pasted or dropped
    image file path does the same;
  - with agent teams on, a team line lists the teammates: ● means working and ○ means idle.
    Shift+Down and Shift+Up view a teammate. Its activity is shown under its name as it happens,
    and what you type goes to it as a message, even during a turn. Going past the last teammate
    returns to the lead;
  - Ctrl+D exits.
- **Commands** (`/help` lists them):
  - model: `/model provider:model`, `/effort`, `/temperature`, and `/set` for any other setting
    the model takes;
  - on the side: `/btw <question>` asks in a copy of the session that may only read, even during
    a turn; the session never sees it. `/memory` shows what is remembered about the project;
  - session: `/resume`, `/clear`, `/rewind`, `/diff`, `/copy`, `/export [file]`,
    `/add-dir <path>`, `/exit`;
  - how it works: `/mode`, `/plan`;
  - what is going on: `/status`, `/context`, `/cost`, `/usage`, `/doctor`;
  - what is installed: `/skills`, `/mcp`, `/agents`, `/hooks`, `/plugins`.
- **`!command`** runs a command yourself. The model sees it, and its output, with your next
  message.
- A `statusLine` command in the settings files replaces the status line (Design.md).
- `--init` and `--maintenance` run the Setup hooks first. `--init-only` runs the Setup `init`
  hooks and the SessionStart `startup` hooks, then exits; on `run` it needs no prompt.
- MessageDisplay hooks change how the model's text is shown in `chat` and in `run`'s text
  output. The log is not changed (ADR 0021 addendum).
- Any other `/command` goes to the session, so `/review`, `/init`, `/compact` and custom
  commands work as they do in `run`.
- On exit it prints the `--resume` line for the session.

### `ramharness serve`

Serves the JSON-RPC control plane until stdin closes (`--stdio`, the default)
or until the process is stopped (`--uds <PATH>`).

| Flag | Meaning |
| --- | --- |
| `--stdio` | serve on stdin/stdout; conflicts with `--uds` |
| `--uds <PATH>` | serve on a Unix domain socket; on Windows the path is a named-pipe rendezvous |
| `--provider`, `--model`, `--root`, `--workspace` | as for `run` |
| `--no-project` | the workspace is only a place for chats without a project: in the workspace-write mode, sandboxed commands without network run without asking (ADR 0088). The desktop app passes it for a chat without a folder |

### `ramharness sessions [--limit N] [--json] [--root DIR]`

Lists recent sessions from `index.db`, newest update first. Each row carries
the session id, status, event count, last sequence number, timestamps and the
session directory.

### `ramharness usage [--days N] [--utc-offset MINUTES] [--json] [--root DIR]`

Adds up the tokens of every model call in the session logs of the last N days (30). Text output has a
line per model. `--json` has a row per session, day and model: `session_id`, `day` (days since 1970,
shifted by `--utc-offset`), `model`, `calls`, `input_tokens`, `cached_input_tokens`, `output_tokens`.

### `ramharness search <TEXT> [--limit N] [--json] [--root DIR]`

Finds the sessions in which you or the agent said the text, latest first, with the words around the
first match. Case and line breaks do not matter. Use `--text=...` for text that starts with a dash.

### `ramharness log <SESSION_ID> [--full] [--json] [--root DIR]`

Replays the durable event log of one session. Without `--full` each payload is
summarized to 120 characters; `--json` prints one object with `segments`,
`torn_tail`, `unclean`, `interrupted_items`, `interrupted_turns`,
`interrupted_tools` and the full `events` array. Reading the log does not
resume or repair it.

### `ramharness update [--check]`

Replaces this binary with the newest release (ADR 0055). It reads the newest tag from
`releases/latest`, downloads your platform's archive and its `.sha256`, refuses on a mismatch,
unpacks it, checks that the new binary reports the new version, then renames it into place. On
Windows the running `.exe` is renamed to `ramharness.exe.old` first; the next run deletes that
file. `--check` only prints whether a newer release is out. It refuses to replace the copy that
came with the desktop app (the app updates that one) or a build in a cargo `target` folder.

### `ramharness version [--json]`

Prints the CLI, protocol, schema and server versions. `--json` returns one
object.

### `ramharness doctor [--json] [--provider NAME] [--model ID] [--root DIR]`

Reports the engine and protocol version, host OS/architecture, session root and
workspace writability, number of sessions on disk, the model a session would start on
(or what is missing for one) and whether its key is present, available sandbox backends, discovered shells
and live session count. Secrets are never printed: the report says whether a
key is configured, not what it is.

### `ramharness skills|mcp|hooks|permissions|agents [--workspace DIR] [--json]`

These commands list what a `run` in that workspace would load (the current folder by default).
Like `run`, they treat the workspace as trusted.

- **`skills`:** each skill's name, description and folder.
- **`mcp`:** the MCP servers that would start (stdio command, or HTTP url), and the entries that
  would be skipped, with the reason. Env and header values are never printed, only their names.
- **`hooks`:** each hook's event, matcher, command and timeout, plus notes on any entries skipped.
- **`permissions`:** each permission rule from settings (decision, tool, command or path, and
  whether it is a user or project rule), plus notes on entries that could not be expressed.
- **`agents`:** each custom subagent type from `.ramharness/agents` or `.claude/agents`: name,
  description and its tools (or all tools). The `task` tool offers them as `subagent_type`
  (ADR 0020).

### Effort

`--effort` (or `--set effort=…`, `/effort`) takes `off`, `minimal`, `low`, `medium`, `high`, `xhigh`
and `max`. Models take different levels. When one refuses `max`, `xhigh` or `minimal`, the request
is sent again with the next lower level, and stderr says so.

### Permission rules in settings

`.ramharness/settings.json` and `settings.local.json`, in the home folder and in a trusted
workspace, take Claude Code's `permissions` block:

```json
{"permissions": {"allow": ["Bash(cargo test:*)", "Read(src/**)"],
                 "ask":   ["Bash(git push:*)"],
                 "deny":  ["Read(./.env)", "Edit(secrets/**)", "WebFetch"]}}
```

- **Tool names.** Claude Code's names map to the ramharness tools that do the same work:
  - `Bash` → `bash` and `pwsh`
  - `Read` → `read`, `glob`, `grep` and `list_dir`
  - `Edit` and `Write` → `edit` and `apply_patch`
  - `WebFetch` → `web_fetch`
  - `WebSearch` → `web_search`
  - `Task` → `task`

  ramharness names and `mcp__server__tool` work as written. `mcp__server` (or
  `mcp__server__*`) is every tool of that MCP server.
- **Web domains.** `WebFetch(domain:docs.rs)` matches pages on that host, and
  `WebFetch(domain:*.python.org)` matches its subdomains. A redirect to another host is not
  followed; the model is told the new URL, and fetching it is a new call the rules check.
- **Commands.** `cmd:*` is a prefix: the command and anything after it. A plain command must
  match exactly.
- **Paths.** A path is a glob. `./x` and `/x` are relative to the workspace, `//x` is the
  absolute path `/x`, and `~/x` is under the home folder.
- **Precedence.** A deny rule wins over an ask rule, which wins over an allow rule.
- **With or without `--permission-mode`.** The rules apply with any mode. Without one, the
  rules alone decide, and a call they do not name runs as before.
- **Ask rules.** An `ask` rule asks on the terminal, or the connected client under `serve`. With
  nobody to answer (`--json`, or no terminal) the call is denied.
- **Default mode.** `"defaultMode"` in `permissions` sets the mode a session starts in when no
  `--permission-mode` or `--plan` is given: `default` (read-only), `acceptEdits`
  (workspace-write), `plan`, `read-only` or `workspace-write`. The last file that sets it wins.
  `bypassPermissions` is refused: full access only comes from the command line.
- **Entries it cannot use** are reported as notes, never guessed (see
  `ramharness permissions`).

`RAMHARNESS_USER_HOME` changes which home folder is read.

`ramharness mcp add NAME -- COMMAND ARGS...` (with `--env KEY=value`) adds a stdio server, and
`ramharness mcp add NAME --url URL` (with `--header "Name: value"`) adds a Streamable HTTP
server. Write secrets as `${ENV_VAR}`, so they are read from the environment and never stored.
`ramharness mcp remove NAME` removes one. Both edit only `~/.ramharness/mcp.json`. An entry is
checked the same way a session checks it before it is written, so plain `http://` to another
host is refused.

In the file, `"timeout"` sets how long one call to a server may take, in milliseconds (default: ten
minutes). Pictures a server returns are shown to models that take images, and what a server says
about how to use it goes into the prompt (up to 2,000 characters).

`ramharness mcp login NAME` signs in to an HTTP server that asks for OAuth. It opens the
browser (`--no-browser` prints the address instead) and waits up to five minutes for the
redirect to a loopback port. The tokens are kept in `~/.ramharness/mcp-auth/`, one file per
server URL. Sessions send the token and refresh it before it expires. `ramharness mcp logout
NAME` forgets them, and `ramharness mcp` marks signed-in servers. When a server needs a
sign-in, a session says so on stderr ("run `ramharness mcp login NAME`"). A call to one of
that server's tools returns the same reason.

### Your ChatGPT plan (`ramharness chatgpt`)

```bash
ramharness chatgpt                 # who is signed in; --json for programs
ramharness chatgpt login           # sign in with the browser (Plus or Pro); --new adds an account
ramharness chatgpt use EMAIL       # change to another signed-in account
ramharness chatgpt logout          # sign out, here and at OpenAI
ramharness models chatgpt          # what the plan offers
```

`login --no-browser` prints the address. The browser has to be on this computer, because it comes
back to `127.0.0.1` (ADR 0062).

### Providers of your own (`ramharness providers`)

Any server that speaks the OpenAI Chat Completions API can answer:

```bash
ramharness providers add groq --title Groq --url https://api.groq.com/openai/v1
ramharness keys add groq                  # not needed for most local servers
ramharness models groq
ramharness chat --provider groq --model MODEL
```

`providers add NAME --url URL` also takes `--title TEXT`, `--key-env VARIABLE` (instead of
`RAMHARNESS_<NAME>_API_KEY`) and `--model ID` (repeatable) for a server that does not list its
models. `providers remove NAME` forgets one, and `providers [--json]` lists them. They are kept in
`~/.ramharness/providers.json`, which never holds a key. Routes, routing files and agents use them
as `NAME:MODEL`. In the desktop app they are under Settings, Providers, where the key goes to the
computer's credential store.

### Provider keys (`ramharness keys`)

```bash
ramharness keys                            # which providers have one; --json for programs
ramharness keys add nvidia                 # asks for the key without showing it
ramharness keys remove nvidia              # forget it; --ending 1a2b for one of several
```

Keys are kept in the computer's credential store: the Windows Credential Manager, the macOS Keychain
or the Secret Service on Linux. The desktop app and the VS Code extension use the same entries.
`keys add` also reads a key from a pipe, and never takes one as an argument, which would stay in the
shell's history. A key variable (`NVIDIA_API_KEY` and so on) wins over the saved key when it is set,
also when it is empty. A computer without a credential store, such as most servers, needs the
variable. With `RAMHARNESS_USER_HOME` set, the saved keys are that home's own.

### Several keys for one provider

Add another with `ramharness keys add`, or separate them by commas in the variable:

```bash
export NVIDIA_API_KEY=first-key,second-key
```

One key is used until the provider refuses it, so its prompt cache keeps working. When the provider
answers 429 (too many requests), 401, 402 or 403, that key rests and the next one takes over in the
same turn. The run only waits when every key is resting. Embeddings and the model list use the first
key. In the desktop app, add keys under Settings, Providers.

### Plugins and skills from elsewhere (`ramharness plugins`)

`ramharness plugins [--json]` lists the plugins sessions load, with what each adds. These commands
change what is in `~/.ramharness/plugins`:

| Command | Meaning |
|---|---|
| `plugins look SOURCE [--name PLUGIN] [--json]` | show what a source offers. For one plugin, also its skills, commands and subagents, and every hook command and server word for word. Nothing is added |
| `plugins add SOURCE [--name PLUGIN] [--seen ID]` | add a plugin, or a folder with a `SKILL.md`. With `--seen`, only if the files still are the ones `look --json` gave that `seen` value for |
| `plugins update NAME` | get it again from where it was added |
| `plugins off NAME`, `plugins on NAME` | keep it without loading it, or load it again |
| `plugins remove NAME` | delete it |

A source is a folder, an https Git address, or `owner/repo` on GitHub. `/path/inside` picks a folder
of the repository and `#branch-or-commit` a version. Collections in Claude Code's marketplace format
work: `ramharness plugins look anthropics/skills`. **A plugin's hooks and servers run programs with
your rights, outside the command sandbox**, so look before you add. The desktop app has the same
under Plugins in the sidebar.

### Custom slash commands (`ramharness commands [--workspace DIR] [--json]`)

A prompt that starts with `/name` runs a custom command, through `run`, `exec` and `serve` alike.

- **Where they live.** A command is a Markdown file in `.ramharness/commands/` or
  `.claude/commands/` (Claude Code's format), in the workspace first, then the home folder.
  `git/commit.md` is `/git:commit`.
- **Arguments.** `$ARGUMENTS` in the body is replaced by the text after the name, and `$1`–`$9`
  by its words. A body with neither gets the arguments appended.
- **Description.** Frontmatter may give a `description`; otherwise the body's first line is used.
- **Anything else is sent as is.** A prompt starting with an unknown `/name`, such as a path, is
  not changed.
- **Listing.** `ramharness commands` lists them, then the built-in ones.
- **Built-in commands.** `/init` asks the model to write or improve `AGENTS.md` for the project;
  `/review` asks for a bug review of the uncommitted changes (or the branch, commit or path
  given), with no edits. A file command of the same name replaces either. `/compact [focus]`
  is handled by the agent loop: it summarizes the conversation so far (the summary keeps what
  `focus` names), logs it like any compaction (`trigger` `manual`) and ends the turn without
  another model call. PreCompact hooks run with matcher `manual`.

A command is only prompt text and runs nothing by itself, so workspace commands need no trust
decision.

### Output styles (`ramharness output-styles [--workspace DIR] [--json]`)

An output style changes how the agent works and replies, as in Claude Code. The built-in ones are:

- `default`: the coding agent;
- `explanatory`: adds `★ Insight` notes about the code and its choices;
- `learning`: leaves small `TODO(human)` pieces for you to write.

A style file is markdown with front matter:

```markdown
---
name: Reviewer
description: Reviews before it changes anything
keep-coding-instructions: true
---
Review the code and list problems before you change it.
```

Style files are read from:

- `~/.claude/output-styles` and `~/.ramharness/output-styles`;
- plugins' `output-styles/`;
- the workspace's `.claude/output-styles` and `.ramharness/output-styles`.

A later style replaces an earlier one of the same name. Without `keep-coding-instructions: true`,
the style replaces the coding rules in the system prompt; the tools stay.

The `outputStyle` setting chooses a style. It is read from `~/.claude/settings.json`,
`~/.ramharness/settings.json`, and the workspace's `.claude` and `.ramharness` `settings.json`
and `settings.local.json`; the last one set wins. `run --output-style NAME` and
`serve --output-style NAME` override the setting. An unknown name in the flag is an error; an
unknown name in the setting falls back to the default with a warning. Subagents keep the default
style. `ramharness output-styles` lists every style and marks the chosen one.

### Language servers (`lsp.json`)

Language servers give the model the deferred `lsp` tool. Its operations are:

- `goToDefinition`, `goToImplementation` and `findReferences`;
- `hover`;
- `documentSymbol` and `workspaceSymbol`;
- `incomingCalls` and `outgoingCalls`;
- `diagnostics`.

After an `edit`, `write`, `apply_patch` or `notebook_edit`, the server's new errors and warnings
for the changed files are added to the tool result. The configuration uses Claude Code's
`.lsp.json` format:

```json
{ "python": { "command": "pylsp", "extensionToLanguage": { ".py": "python" } },
  "rust":   { "command": "rust-analyzer", "extensionToLanguage": { ".rs": "rust" } } }
```

Optional fields are `args`, `env`, `initializationOptions`, `settings` and `startupTimeout`
(milliseconds). Servers are read from:

- `~/.ramharness/lsp.json`;
- plugins (`.lsp.json` or the manifest's `lspServers`);
- in a trusted workspace only, `.ramharness/lsp.json` and `.lsp.json`.

A server starts the first time it is needed and stops with the session.

### `ramharness index build|status|search ...`

Builds, inspects and queries the local retrieval index described in
[`rag.md`](rag.md).

| Command | Meaning |
| --- | --- |
| `ramharness index build` | index the workspace, updating only changed files |
| `ramharness index status` | print the generation, provider, counters and sizes |
| `ramharness index search <QUERY>` | run one hybrid query and print cited results |

All three accept `--root DIR`, `--provider local|nim`, `--model ID` and
`--dimension N`. `build` adds `--max-chars N`; `search` adds `--limit N`,
`--candidates N`, `--path-prefix P` and repeatable `--language L`. `--json`
prints one object or array. `status` and `search` require the exact generation
to exist; they print the build command when it does not.

### `ramharness exec [PROMPT]`

A compatibility alias for `run` with the fork's exec flags. It runs one turn on
the session actor:

| `exec` flag | Actor meaning |
| --- | --- |
| `PROMPT`, `-`, or none | the prompt; `-` or none reads stdin, and piped stdin after a prompt is appended as a `<stdin>` block |
| `--provider NAME` | provider; else `--local-provider`, else `--oss` (raminfer), else `RAMHARNESS_PROVIDER`, else `raminfer` |
| `-m, --model ID` | model id |
| `--agent-profile P`, `--context-window N` | as `run --profile` and `run --context-window` |
| `-s, --sandbox MODE` | `--permission-mode` (same names); `--yolo` is `danger-full-access` |
| `-C, --cd DIR` | workspace |
| `--json` | the NDJSON schema below (not the fork's thread events) |
| `-o, --output-last-message FILE` | writes the turn's final message |
| `--ephemeral` | a temporary session root, removed after the turn; no checkpoints |
| `--worktree` | as `run --worktree` (not with `--ephemeral`) |
| `--variant FILE` | as `run --variant` |

`run --worktree [NAME]` (and `exec --worktree`) runs the turn in a new git
worktree made from `HEAD` on branch `ramharness/NAME` (default: the session id,
else `run-<millis>`), under `<root>/worktrees/`. Uncommitted changes in the
workspace are not in it. At the end an unchanged worktree is removed with its
branch; a changed one is kept, and its path and branch are printed and added to
the `--json` result as `worktree` (ADR 0023).

During a session, the agent can move by itself. `enter_worktree` makes a worktree the same way
and moves the session into it, in the same turn. `exit_worktree` moves the session back; its
`action` is `keep` or `remove`, and `remove` needs `discard_changes: true` while there are
changes. A resumed session opens in its worktree again (ADR 0047).

`run --variant FILE` (and `exec --variant`) applies a harness variant
(`ramharness.variant.v1`, ADR 0024): extra working rules and lessons in the
system prompt, replacement tool descriptions, disabled tools, the step limit, the
meter and the context-management thresholds. `ramharness variant-check FILE`
validates one against this host's standard profile (unknown tool names are
refused) and prints it normalized. The Harness Lab's `evolve` command writes and
scores variants.

Network (`run`, `exec`, `serve`): commands start with the network off. `web_search` always works, and
`web_fetch` opens the pages a search found; neither is asked about (ADR 0066).
`--allow-network` lets shell commands reach the network (the sandbox's network
mode becomes `allow`) and `web_fetch` open any page. `web_fetch` reads one
https page (or http on localhost) and returns it as text: scripts and styles are
dropped, headings, lists, links and tables are kept, and long pages come in
parts (`offset`, `max_chars`, default 20 000 characters). `find` returns only the passages
that hold a phrase, or the closest ones, with their places. The newest pages are kept for 15 minutes, so reading on
does not download again. Redirects are followed
up to five times, each one checked again. The page is wrapped in
`<page-content untrusted="true">` so the model treats it as data. A session
with a permission mode (`--permission-mode`) also gets `web_fetch`: the call is
class `browser`, so `read-only` and `workspace-write` ask before each fetch, and
`danger-full-access` or an allow rule lets it through. Without either flag the
tool answers `network_off`. See ADR 0026.

A page that stays almost empty until its JavaScript runs is read with Jina Reader (`r.jina.ai`),
which opens it in a browser. The page's address goes to Jina, nothing else does, and the result says
so. An address on this computer or a private network is never sent, nor one with a password or a
token in it. It works without a key, 20 pages a minute; `JINA_API_KEY` allows more. Pages that refuse
the request (401, 403, 429) stay errors. `RAMHARNESS_READER=off` turns it off.

Web search: the same sessions get `web_search` (Claude Code's `WebSearch`). It takes a
`query`, `max_results` (default 8, at most 20) and optional `allowed_domains` /
`blocked_domains` (a domain also matches its subdomains). Results are a numbered list of
title, URL and snippet inside `<search-results untrusted="true">`; the model reads a page
with `web_fetch`. No key is needed. The search words go to these, one after another, until one
finds something:

| Service | Key | |
|---|---|---|
| Exa | not needed; `EXA_API_KEY` raises its limit | its public search for agents |
| DuckDuckGo | none | its results page, which asks for a captcha after a few searches |
| TinyFish | `TINYFISH_API_KEY` | only with a key |
| Jina | `JINA_API_KEY` | only with a key |
| Tavily | `TAVILY_API_KEY` | only with a key |
| Firecrawl | not needed; `FIRECRAWL_API_KEY` raises its limit | refuses some networks without a key |

Save a key with `ramharness keys add tinyfish`, or in the app under Settings, Providers. A service
that failed is asked last for ten minutes, and after two that found nothing no other is asked.
`RAMHARNESS_SEARCH` names the services to use, in order, such as `jina,exa`; then no other gets
your words. Without it, a `BRAVE_SEARCH_API_KEY` makes Brave Search the only one, and so does a
`RAMHARNESS_SEARXNG_URL` for your own SearXNG instance (JSON format on). Like `web_fetch` it is class `browser` and deferred
behind `tool_search` (ADR 0030). See the ADR 0026 addendum.

File mentions: `@path` in a prompt (at its start or after a space; `@"a b.md"` for spaces)
brings a workspace file with it. Text up to 100 KB goes in as a note, and an image is shown as a
picture to models that take images. Mentions are checked by the policy as reads, so a deny
rule stops them with a note. A mention that is not a workspace file is ignored, since it may
be a handle or an e-mail address. At most 10 files per prompt.

Images (`run`, `serve`): models whose name says they take images (`vl`, `vision`, `omni`,
Gemini, GPT-4o and similar) get a `view_image` tool. It shows them a PNG, JPEG, GIF or WebP file
from the workspace, up to 5 MB, and is checked by the policy as a read of that file. `--vision`
offers it to any model. See ADR 0028.

Routing flags (`run`, `exec`, `serve`; a route is `provider` or `provider:model`):

| Flag | Meaning |
| --- | --- |
| `--fallback ROUTE` | model to try when the one before it fails; repeatable, in order (ADR 0017) |
| `--summarizer ROUTE` | model that writes compaction summaries |
| `--escalate-to ROUTE` | stronger model a turn moves to after 3 failed tool calls or 12 steps |
| `--routing FILE` | routing file to read instead of `~/.ramharness/routing.json` (ADR 0025) |

A routing file (`ramharness.routing.v1`) sets the same routes once and picks a
variant for each model:

```json
{
  "schema": "ramharness.routing.v1",
  "default": "nim:nvidia/nemotron-3.5-bolt-e4b",
  "fallbacks": ["nim:qwen/qwen4-35b-a3b"],
  "summarizer": "nim:nvidia/nemotron-3.5-bolt-e4b",
  "escalate_to": "nim:qwen/qwen4-35b-a3b",
  "variants": {
    "nim:nvidia/nemotron-3.5-bolt-e4b": "variants/bolt.json",
    "gemini": "variants/gemini.json"
  },
  "models": {
    "haiku": "nim:nvidia/nemotron-3.5-bolt-e4b",
    "opus": "nim:qwen/qwen4-35b-a3b"
  }
}
```

It is read from `--routing FILE`, else from `.ramharness/routing.json` in the
home folder (`RAMHARNESS_USER_HOME` overrides the home folder), and never from
a workspace, so a cloned repository cannot choose where its code is sent. Every
field is optional. A flag wins over the file field by field: `--provider` over
`default`, `--fallback` over `fallbacks`, and so on; `--variant` over the
variant the file names. A variant key is `provider:model` or a bare provider
(any of its models); the exact key wins. Variant paths are relative to the
file's folder. A route or variant file that does not load stops the run with
the file named in the message. `models` maps the names custom agents use on
their `model:` line (`haiku`, or any name you choose) to routes; see ADR 0020.

`exec` is `run` with exec-style flag names (`-m`, `-C`, `-s`, `-o`, `--yolo`,
`--oss`, `--add-dir`, `--ephemeral`). The fork's own exec loop was removed from
the binary (ADR 0051). Its options (`--legacy`, `resume`, `fork`, `review`,
`--image`, `--output-schema`, `--profile`) stop with a message that names what
to use instead; `--approve-for-me`, `--cyber-access-program` and the top-level
`-c key=value` are no longer accepted.

## NDJSON schema (`run --json`)

Every line is one JSON object with a `type` field.

```json
{"type":"session","session_id":"demo","session_dir":"...","agent_id":"ramharness","provider":"echo","resumed":false}
{"type":"event","session_id":"demo","event":{"seq":1,"kind":"turn.started","recorded_at_ms":1792898445729,"payload":{"turn_id":"...","turn_index":1,"prompt":"hello"}}}
{"type":"event","session_id":"demo","event":{"seq":6,"kind":"turn.completed","recorded_at_ms":1792898445748,"payload":{"turn_id":"...","message":"echo: hello","usage":{"input_tokens":1,"output_tokens":2,"total_tokens":3}}}}
{"type":"result","session_id":"demo","turn_id":"...","status":"completed","message":"echo: hello","reason":null,"error":null,"usage":{"input_tokens":1,"output_tokens":2,"total_tokens":3}}
```

- `session` is always the first line. On `--resume` it also carries `turns`,
  `messages`, `last_seq`, `recovery` and `notice` and sets `resumed` to `true`.
  `recovery.unclean` is `false` and `notice` is `null` after a clean end; an
  unclean resume adds the interrupted turns/tools, the reap counts and the
  notice text.
- `event` lines are the durable events of this turn in sequence order:
  `turn.started`, `item.started`, `item.delta`, `item.completed`,
  `turn.completed` (or `turn.failed` / `turn.cancelled`). When the prompt was a
  `/command`, `turn.started` has its full text in `prompt` and what was typed in
  `typed`.
- `result` is always the last line and repeats the terminal summary:
  `status` is `completed`, `failed` or `cancelled`; `message` is the final
  reply; `reason` and `error` explain a failure; `usage` carries token counts.
  With a model provider, `usage_by_model` splits the tokens by
  `provider:model` (`{"nim:...": {"calls": 8, "total_tokens": 41230}}`), so a
  routed turn shows what each model cost. Without `--json`, a turn that used
  more than one model prints the same split on stderr as a `[tokens]` line.

A script can consume the stream without knowing the event vocabulary: read
`type` and stop at `result`.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | success |
| 1 | runtime failure (I/O, event log, internal error) |
| 2 | usage error; clap also exits 2 for an unknown flag or a missing argument |
| 3 | policy denied (for example a budget was exhausted) |
| 4 | the turn was cancelled |
| 5 | the named session does not exist |
| 6 | the provider is unavailable (unknown name, missing key, unreachable host) |

The codes are stable and are covered by tests in `ram-cli`.

## JSON-RPC control plane

`ramharness serve` speaks line-delimited JSON-RPC 2.0: one UTF-8 JSON object per
line, terminated by `\n`. Requests on one connection are handled concurrently,
so `session/cancel` can arrive while `session/prompt` is still streaming;
responses carry the request `id` and may interleave with `event`
notifications. A client must wait for a method's response before depending on
its effect (in particular, wait for `session/start` before prompting).

### Methods

| Method | Params | Result |
| --- | --- | --- |
| `initialize` | optional `Hello` (`protocol`, `schema_version`, `capabilities`) | negotiated schema version and capabilities |
| `version` | none | engine, protocol, schema and root |
| `doctor` | none | the same report as `ramharness doctor --json` |
| `session/start` | optional `session_id`, `agent_id`, `provider` | session id, directory, agent and provider |
| `session/resume` | `session_id`, optional `provider` | session id, directory, `turns`, `messages`, `last_seq`, `recovery`, `notice` |
| `session/title` | `session_id`, `model` (`provider:model`) | `title`: a short name for the chat, asked of that model, or `null` when it gave none |
| `session/fork` | `session_id`, optional `before_seq` (the `seq` of a `turn.started`) | `session_id` of the copy, `forked_from`, `events`. Copies the log up to that turn, or every finished turn, into a new session to resume. The original is only read (ADR 0058) |
| `session/prompt` | `session_id`, `prompt`, optional `images` (up to 20 `data:image/...;base64,` URLs, 5 MB each) | terminal turn summary; streams `event` notifications |
| `session/cancel` | `session_id` | `{ "cancelled": true }` |
| `session/jobs` | `session_id`, optional `stop` (a job id) | `{ "session_id", "jobs": [{ "id", "tool", "summary", "seconds" }] }`: what runs in the background. With `stop` that job is stopped first, and the model is told at its next step that the user did it |
| `session/steer` | `session_id`, `message` | `{ "session_id", "queued": true }`. The running turn reads it at its next step, as a `steer` note (ADR 0049). Refused when no turn is running: send it with `session/prompt` |
| `session/mode` | `session_id`, optional `plan` (bool), optional `permission_mode` (`read-only`, `workspace-write`, `danger-full-access`, `sandbox-only`) | the session's `plan`, `permission_mode` and whether it `changed`; neither field only reads the mode. The change applies from the next turn, which tells the model in a logged note. A client cannot raise the permissions above the server's `--permission-mode`, unless the server runs with `--any-permission-mode` (the desktop app does) |
| `session/model` | `session_id`, `model` (a route such as `nim:<id>`), optional `confirm` (bool), optional `vision` (bool: whether it takes images; else its name decides), optional `context_window` (tokens) | the session's model from its next turn; PreModelSwitch hooks may refuse it (ADR 0021) |
| `session/settings` | `session_id` and any of the provider's settings, by name (`temperature`, `effort`, `top_p`, ...) | the settings now in force. They replace the earlier ones, from the next model call. `ramharness models --json` lists what each provider takes (ADR 0056) |
| `session/end` | `session_id` | `{ "ended": true }` |
| `session/rewind` | `session_id`, optional `checkpoint` (an id from `checkpoint.created`; default the latest), optional `apply` (bool) | `checkpoint_id`, `plan`, `warnings`, `noop`, `applied`. Without `apply` it only plans. An open session is rewound between turns (a running turn gets `TurnBusy`), and the next turn's model is told (ADR 0011) |
| `session/events` | `session_id`, optional `since` | durable events with `seq >= since` and `last_seq` |
| `team/list` | `session_id` (a lead) | `team` (its name, or null) and `members`: `name`, `session_id`, `agent_type`, `working` |
| `team/message` | `session_id`, `to`, `message` | `sent`; the teammate reads `[message from user] ...` |
| `session/list` | optional `limit` (default 50) | recent index rows plus a `live` flag |

`session/prompt` writes one notification per durable event before returning:

```json
{"jsonrpc":"2.0","method":"event","params":{"session_id":"demo","event":{"seq":3,"kind":"item.delta","recorded_at_ms":0,"payload":{"turn_id":"...","item_id":"msg-1","delta":"hel"}}}}
```

Besides the turn, item, tool and approval events, two kinds show work in progress. A client can
ignore both:

| Kind | Payload | Meaning |
| --- | --- | --- |
| `reasoning.delta` | `turn_id`, `item_id`, `delta` | the model's reasoning as it streams, when the provider sends it. The model that wrote it gets it back in the later steps of the same turn, never in a later turn or after a replay |
| `model.retry` | `turn_id`, `limited`, `wait_secs`, `attempt`, `attempts`, `reason` | the provider asked to wait (`limited`) or did not answer, and the call is tried again after `wait_secs` |
| `tool.input` | `turn_id`, `tool`, `target`, `bytes` | the model is still writing a long tool call, such as a new file |

### Transcript

```text
{"jsonrpc":"2.0","id":1,"method":"initialize"}
{"jsonrpc":"2.0","id":1,"result":{"protocol":"ramharness","schema_version":{"major":1,"minor":1},"capabilities":{...},"server":{"name":"ramharness","version":"0.2.0"}}}
{"jsonrpc":"2.0","id":2,"method":"session/start","params":{"session_id":"demo"}}
{"jsonrpc":"2.0","id":2,"result":{"session_id":"demo","session_dir":"...","agent_id":"ramharness","provider":"echo"}}
{"jsonrpc":"2.0","id":3,"method":"session/prompt","params":{"session_id":"demo","prompt":"hi"}}
{"jsonrpc":"2.0","method":"event","params":{"session_id":"demo","event":{...}}}
{"jsonrpc":"2.0","id":3,"result":{"session_id":"demo","turn_id":"...","status":"completed","message":"echo: hi",...}}
{"jsonrpc":"2.0","id":4,"method":"session/end","params":{"session_id":"demo"}}
{"jsonrpc":"2.0","id":4,"result":{"session_id":"demo","ended":true}}
```

### Errors

Standard JSON-RPC codes (`-32700` parse, `-32600` invalid request, `-32601`
method not found, `-32602` invalid params, `-32603` internal) plus the engine
registry:

| Code | Kind | Meaning |
| --- | --- | --- |
| -32001 | `session_closed`, `turn_busy`, `core` | the engine cannot run the request now |
| -32002 | `budget_exhausted` | policy denied the turn |
| -32003 | `cancelled` | the turn was cancelled |
| -32004 | `session_not_found` | the session is not live and has no durable log |
| -32005 | `provider_unavailable` | unknown provider, missing key or unreachable host |

Every engine error carries `error.data.kind`, so a script never parses the
message. The registry lives in `ram-protocol` and its schema is committed and
drift-checked.

## Environment

| Variable | Effect |
| --- | --- |
| `RAMHARNESS_SANDBOX_TOOLCHAINS` | `0` hides the developer tools outside the workspace from sandboxed commands |
| `RAMHARNESS_SANDBOX_ENV` | More of your environment variables that sandboxed commands get, as `NAME,NAME`. Common build settings without secrets (`PYTHONPATH`, `VIRTUAL_ENV`, `JAVA_HOME`, `CFLAGS` and others) are always passed on |
| `RAMHARNESS_HOME` | base directory; sessions default to `$RAMHARNESS_HOME/ram-events` |
| `NVIDIA_API_KEY` | key for `--provider nim`, or several separated by commas; never written to a session |
| `RAMHARNESS_NIM_BASE_URL` | overrides the NIM base URL, for a local compatible server |
| `RAMHARNESS_USER_HOME` | folder user-level skills, MCP servers and hooks are read from, instead of the home folder; the Harness Lab points it at each run's own folder |
| `RAMHARNESS_AGENT_TEAMS` | `1` turns on agent teams for top-level sessions: `spawn_teammate`, `team_wait`, the shared task list, and `send_message` to teammates (ADR 0046). Claude Code's `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` works too |
| `RAMHARNESS_AUTO_MEMORY` | `0` turns off auto memory, the per-project notes kept in `~/.ramharness/projects/<key>/memory` (ADR 0036) |
| `RAMHARNESS_APPROVAL_TIMEOUT_SECS` | how long a client has to answer an approval before it counts as denied, for clients that keep showing it, such as the desktop app |
| `RAMHARNESS_NO_UPDATE_CHECK` | `1` stops `chat` from checking, once a day, whether a newer release is out (ADR 0055) |
| `RAMHARNESS_BROWSER` | `off` turns the `browser` tool off, `headless` works without a window, a path names the browser to use. Without it: the installed Chrome, Edge, Brave or Chromium, with a profile of its own (ADR 0087) |
| `RAMHARNESS_UPDATE_URL` | the repository URL `update` and that check read releases from, for a fork or a test server |
| `GEMINI_API_KEY` | key for `--provider gemini` (Google's OpenAI-compatible endpoint; default model `gemini-3.5-flash-lite`) |
| `RAMHARNESS_GEMINI_BASE_URL` | overrides the Gemini base URL |

NIM models used in development:

- `nvidia/nemotron-3.5-super-vl-120b-a12b` (primary)
- `nvidia/nemotron-3.5-lightning-30b-a3b` (smaller, faster)
- `qwen/qwen4-35b-a3b`, `nvidia/nemotron-3.5-bolt-e4b` (small) and
  `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning`, all under 1 s to first token
  (measured 17 December 2026)

NIM rate-limits per key (HTTP 429). About 16 concurrent sessions on one key failed runs
after six retries, so keep parallel NIM sessions to about four and spread wider sweeps
across providers.

NIM is a development and testing provider. Requests go directly to the
OpenAI-compatible endpoint; there is no gateway in the engine path.

## Crash recovery

A session resumed after a hard kill never re-runs a turn or a tool. The log is
repaired with `turn.interrupted`, `tool.interrupted` and `log.recovered`
markers, orphaned tool processes are reaped, `session.resumed` carries the
recovery detail, and one `system.notice` tells the client and the model that
the previous run ended unexpectedly and that nothing was re-run. A clean start
is unchanged.

`session/resume` returns the same detail as a `recovery` object plus a `notice`
string; `ramharness log --json` exposes it without resuming. The full contract,
including process identity and platform limits, is in
[recovery.md](recovery.md); the design is in
[ADR 0009](adr/0009-crash-recovery.md).

## Limits

- One prompt per `run`. Use `chat`, `run --continue` or `serve` for more.
- `serve` keeps sessions in memory; after a restart, resume them from the log with
  `session/resume`. Scheduled prompts resume on their own.
- Unix domain sockets on Windows use `uds_windows`, because the standard library's Windows UDS
  API is still unstable.
