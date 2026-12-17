# ADR 0032: Plugins in Claude Code's format

Status: accepted, 18 December 2026

## Context

Claude Code plugins put skills, commands, agents, hooks and MCP servers in one folder, described
by `.claude-plugin/plugin.json`. ramharness already reads each of these from `.claude/` and
`.ramharness/`. Without plugin support, a user's plugins do nothing here. The format below was
checked against Claude Code's plugin reference (code.claude.com/docs/en/plugins-reference) on
18 December 2026.

## Decision

`ram-agent/src/plugins.rs` finds plugins. The existing discoverers each add a plugin's
components:
- `skills::Skills::discover`
- `commands::Commands::discover`
- `agents::discover`
- `hooks::Hooks::discover`
- `ram_mcp::discover`

So every place that lists or loads them sees plugins too: sessions, subagents, `serve`, and the
`skills`, `commands`, `agents`, `hooks` and `mcp` listings.

- **Sources, all chosen by the user and never by a workspace:**
  - `--plugin-dir DIR` (global flag, repeatable), origin `inline`;
  - each folder in `~/.ramharness/plugins/`, origin `local`;
  - Claude Code marketplace installs that `enabledPlugins` turns on in
    `~/.claude/settings.json`, read from `~/.claude/plugins/cache/<marketplace>/<name>/<version>/`
    (the newest version folder; the layout the reference documents).

  `"name@origin": false` in `enabledPlugins`, in either settings file, turns one off. Marketplace
  and name parts must be plain path components.
- **Manifest:**
  - optional; without it the folder name is the plugin's name;
  - names are lower-case kebab-case;
  - paths must start with `./` and resolve inside the plugin, as in Claude Code;
  - `skills` adds to `skills/`; `commands` (a path, a list or an object map with
    `source`/`content`) and `agents` replace their folders;
  - `hooks` and `mcpServers` (inline, a path, or a list) merge with `hooks/hooks.json`
    (wrapped in `"hooks"`) and `.mcp.json`;
  - a plugin that holds only a root `SKILL.md` is one skill.
- **Names:**
  - skill `plugin:skill`, command `/plugin:command`, agent `plugin:agent`;
  - MCP server `plugin_<plugin>_<server>`, so tools are `mcp__plugin_<plugin>_<server>__<tool>`,
    as in Claude Code.
- **Variables:** `${CLAUDE_PLUGIN_ROOT}`, `${CLAUDE_PLUGIN_DATA}` and `${CLAUDE_PROJECT_DIR}` are
  expanded:
  - in skill instructions, command bodies and agent prompts;
  - in hook commands;
  - in every string of an MCP server entry.

  Hook processes also get the three variables in their environment. The data folder is
  `~/.ramharness/plugins-data/<name>-<origin>`.
- **Trust:** the user installed plugins in their own home or named them on the command line, so
  plugin hooks and MCP servers run like the user's own settings. A workspace cannot add a plugin.
- **Not loaded yet:** LSP servers, output styles, monitors, themes, `userConfig`, `bin/` on PATH,
  dependencies. Installing from marketplaces stays with Claude Code (`claude plugin install`);
  ramharness reads what Claude Code installed.

## Verification

- Unit tests in `plugins.rs` (6):
  - components and replace-versus-add rules;
  - path escapes refused;
  - a folder with no manifest, and bad names;
  - home and marketplace discovery with `enabledPlugins` on and off, and a `../` marketplace
    refused;
  - variable expansion, and expanded text reaching the skill answer, the command prompt and the
    agent list.
- CLI test `plugins_from_home_and_plugin_dir_give_every_component`:
  - `ramharness --plugin-dir … plugins --json` lists `solo@inline` and `deploy@local` with
    `deploy:check`, `/deploy:status`, `deploy:reviewer`, one hook event and
    `plugin_deploy_api`;
  - `hooks` shows the plugin hook;
  - `mcp --json` shows the server with the root expanded.
- **Live, NIM Super VL:** a `release` plugin given with `--plugin-dir`, whose skill `notes` demands
  the first line `# Release ORCHID-7`. Asked for release notes, the model loaded the skill and
  wrote `RELEASE.md` starting with that line. In the same run it first called `write`, Claude
  Code's Write tool, which ramharness lacked; that tool is the next change.

## Addendum, 18 December 2026: `bin/` on the shell's PATH

As in Claude Code, executables in a plugin's `bin/` folder can be run by name from the shell
tools.
- Each enabled plugin's `bin/` folder goes first on the sandbox's PATH, and is exposed read-only
  (`ram_tools::policy::with_path_dirs`), so the sandboxed shell can run what is in it and cannot
  change it.
- Plugin `output-styles/` (ADR 0037) and `.lsp.json` or `lspServers` (ADR 0038) are read as
  well.
- Verified:
  - A unit test checks that the folder comes first, is listed once, and is a read-only root.
  - Live, NIM Super VL: a plugin's `bin/greet.cmd` was run as `greet ramya` through `pwsh` in
    the MXC sandbox (`backend=mxc`), and printed `hello from the greeter plugin, ramya`.
