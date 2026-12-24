# Claude Code in depth: skills, plugins, MCP, connectors, artifacts

Written 23 December 2026, for people and agents who work on ramharness. It goes with
[other-harnesses.md](other-harnesses.md), which covers the request, the tools and the prompts.

**How we know.** Three sources, marked in the text where it matters:

- *seen*: Claude Code 2.1.309 ran with an empty profile against a small server of ours, with a test plugin and a stub
  MCP server. We read what it sent.
- *docs*: its public documentation (code.claude.com), read that day.
- *our code*: ramharness at `f581f4c`, read the same day. We have not run a test for each row. Gaps 1, 2, 6 and 7 were closed the same day,
  after v0.4.11, with tests, and gaps 3, 4, 5, 9 and 10 in v0.4.15.

Everything is in our own words. We did not see the claude.ai side (the artifact viewer, the connector service), because
that needs an account; for those there is only the documentation.

## Gaps this study found in ramharness

The first three change what a user can rely on, so they come before new features. *Closed* means fixed, in v0.4.12 or v0.4.15.

| # | Gap | What happened at v0.4.11 | Where |
|---|---|---|---|
| 1, *closed* | `disable-model-invocation` in a skill is ignored | A skill its author marked "only when a person asks" is listed for the model, which can load it | `ram-agent/src/skills.rs` |
| 2, *closed* | `disallowedTools` in an agent file is ignored | The helper keeps tools its author took away. The permission policy still applies | `ram-agent/src/agents.rs` |
| 3, *closed* | Pictures from MCP tools are dropped | The model reads "[image content omitted]", so a screenshot from a browser server is lost | `ram-mcp/src/lib.rs`, `render` |
| 4, *closed* | A server's own instructions are not passed on | The model does not learn what a server is for, which matters most when its tools are deferred | `ram-mcp/src/lib.rs` |
| 5, *closed* | A long result loses its middle | Claude Code keeps all of it in a file | `ram-tools/src/reduce.rs` |
| 6, *closed* | Skill arguments are not filled in | `$ARGUMENTS` stays as it is in a skill. Our commands do fill it in | `skills.rs`, `instructions` |
| 7, *closed* | A skill without `name` or `description` is skipped | Claude Code uses the folder name and the first line. So do we: the folder name since v0.4.12, the first words after v0.4.15 | `skills.rs`, `load` |
| 8, *closed* | Skill descriptions are cut at 300 characters | Claude Code cuts at 1,536, with `when_to_use` added. 16 of the 29 descriptions we measured were longer than 300. Now up to 1,024 each while the whole list stays under 6,000, and never less than 300 | `skills.rs`, `load` |
| 9, *closed* | Tool list changes during a session are not followed | A server that adds a tool later needs a new session | `ram-mcp/src/lib.rs` |
| 10, *closed* | An MCP call stops after 120 seconds. Now 600, or the server's `timeout` | Claude Code waits longer and moves long calls to the background | `ram-agent/src/external.rs` |

## Skills

- **In the prompt** there is only a name and a description for each. The text comes when the skill is used (*seen*).
  We do the same.
- **Loading** (*seen*): the tool answers with one short line, and the instructions arrive as a user message that starts
  with the skill's folder. With us they are the tool's result.
- **Filled in before the model reads it** (*seen*): the arguments, the plugin's folder, and the output of `` !`command` ``
  lines. We do all three (the arguments when a person types
  `/name words`), and run a workspace skill's commands only in a trusted workspace.
- **Who may start it** (*seen*): a skill can be for people only. The model is then refused, told to ask the user to type
  the command, and told not to do the same steps by another route.
- **Front matter** (*docs*): 20 fields. We read three. Beyond those in the table, the useful ones are `allowed-tools`,
  `context: fork` (run it in a helper and return only the result), `paths` (offer it only for matching files) and
  `model`.
- **Size** (*seen*): its built-in skills run from 1,600 to 293,000 characters. A small prompt can hide a very large
  skill.
- One of its skills starts four reviewers side by side: reuse, simplicity, speed, and whether the change sits at the
  right level.

## Plugins

- **What one can hold** (*docs*): skills, commands, agents, hooks, MCP servers, language servers, programs, themes,
  output styles, channels and monitors. We load the same format from the same places, except themes, channels and mods.
- **Settings**: a plugin can ask the user for values, and secrets are kept apart. We have this.
- **Trust** (*docs*): a plugin from a repository loads only after the folder is trusted, its servers are approved one by
  one, and its monitors do not run. Ours never come from a workspace at all, which is stricter.
- **Mods** (*docs*) are the new part: JavaScript that runs inside Claude Code. A mod can draw a panel, change how a tool
  call looks, answer a tool call itself, or add a command that needs no model. They are powerful and need full trust in
  the author. Not for us now.
- **Hooks** (*docs*): 35 events. We have all but one, `CwdChanged`.

## MCP

- **Names** are `mcp__server__tool` in both (*seen*).
- **Loading on demand** (*seen*): by default every MCP tool is only named, and a search tool loads what is needed. We do
  this once the tool texts would take more than 10% of the window. A server or one tool can be marked "always load"
  (*docs*); ours cannot.
- **Long results** (*seen*): a result of 300,000 characters went to a file, with a note to read it in parts. The limits
  are 25,000 tokens or 50,000 characters (*docs*).
- **Pictures** (*seen*) are shown to the model and also saved, with the path in the text.
- **Resources, prompts and questions to the user**: both have them. It also tells a server which folders are open
  (roots); we do not.
- **Sign-in with OAuth**: both have it.

## Connectors

- A connector is a remote MCP server that is attached to the claude.ai account instead of the computer (*docs*). The
  account holds the sign-in, so it works in the web app, the desktop app and Claude Code without setting it up again.
- They need a claude.ai login. With an API key or another provider they do not load.
- If the same address is also set up locally, the local one wins.
- Some services accept only claude.ai's own sign-in address, so no other program can use those servers that way.
- **Ours**: 11 well-known servers to add by name, with sign-in on the user's computer. No account is needed and no
  sign-in passes through us. The cost is one setup per computer. A shared version would need a hosted service, which the
  owner has put off.

## Artifacts

- In Claude Code an artifact is a page it **publishes to claude.ai** from an HTML file (*docs*). It is private first, has
  one address that stays the same, and gets a new version with each update.
- Around that there is sharing with people or everyone, comments, editors, a gallery, and templates.
- **Live data**: a page can call the viewer's own connectors. Each viewer is asked first, and the page never sees a
  sign-in. This is the part we have nothing like.
- **Limits**: scripts only from six public hosts, fonts from Google Fonts, no other network, 23 MiB, and downloads only
  through the viewer.
- When two people edit, a publish that was built on an old version is refused and has to be merged.
- It needs a claude.ai login; with an API key it writes a plain file.
- **Ours** are local: pages, drawings, diagrams and documents beside the chat, with versions and a library, for any
  model, with no account. Sharing means sending the file.

## Other parts

- **Helpers** (*seen*) start in the background. The main model is told that it knows nothing of the result until the
  notice comes, and not to do the same work meanwhile. The notice carries tokens, calls and time.
- **Workflows** (*docs*): the model writes a script that runs many helpers. The script holds the results between steps,
  so the chat stays small.
- **Code mode** (*docs*, experimental): the model writes one piece of code that makes several tool calls. OpenCode has
  the same idea behind a flag.
- **Advisor** (*docs*): a second, stronger model to ask. It is being switched off in January 2027 in favour of one
  strong model, so we need not build it.
- **Caching** (*docs*): what never changes comes first, and additions go at the end. Changing the model or, on most
  models, the effort makes the next turn read everything again.

## Order of work

1. ~~Gap 8, with a measurement.~~ Done after v0.4.15.
2. `context: fork`, `agent` and arguments for skills: done after v0.4.15.
3. Later: `allowed-tools` for skills (it would skip questions, so the owner decides), `paths`, "always load", roots.
