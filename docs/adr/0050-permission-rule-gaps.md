# ADR 0050: Whole MCP servers, web domains and a default mode in permission rules

Status: Accepted, 19 December 2026.

## Context

ramharness reads permission rules in Claude Code's syntax from `.ramharness/settings.json` and
`settings.local.json` (in the home folder and in a trusted workspace). Three kinds of entry were
reported as notes and skipped:

- `mcp__server`, which names every tool of one MCP server;
- `WebFetch(domain:example.com)`, which names the pages of one host;
- `permissions.defaultMode`, the mode a session starts in.

A settings file written for Claude Code lost those entries.

## Decision

- **Whole MCP servers.** `mcp__server` and `mcp__server__*` become a rule on the tool
  `mcp__server__*`. A rule's `tool` now matches the exact name, `*`, or a name that ends in `*`
  as a prefix. The prefix keeps the trailing `__`, so `mcp__git` does not cover the server
  `mcp__github`. A rule for one tool (`mcp__github__delete_repo`) still works alongside it. A
  deny rule wins as before.
- **Web domains.** `WebFetch(domain:host)` becomes a rule on `web_fetch` with a new field,
  `domain`. The rule matches when the host of the call's `url` argument equals `host`.
  `domain:*.host` matches any subdomain, but not `host` itself.
  - The URL is parsed with the `url` crate. Userinfo (`https://docs.rs@evil.com`), look-alike
    suffixes (`evildocs.rs`, `docs.rs.evil.com`), letter case and a trailing dot are handled.
  - A call with no `url`, or a URL that does not parse, matches no domain rule.
  - An entry that is not `domain:host` (for example `WebFetch(https://x.io)`) is a note.
- **Redirects.** `web_fetch` follows redirects by hand. Before this change, it would follow one
  to any host, so an allow rule for one host could end up fetching another. A redirect to a
  different host is now returned to the model ("redirected: A redirects to B"). Fetching B is a
  new call that the policy checks. Redirects within the same host are followed as before. Claude
  Code's WebFetch also reports a cross-host redirect instead of following it.
- **Default mode.** `permissions.defaultMode` sets the mode a session starts in. It applies only
  when neither `--permission-mode` nor `--plan` is given, because the command line always wins.
  - The values map as follows: `default` → read-only (reads automatic, writes and commands
    asked), `acceptEdits` → workspace-write, `plan` → plan mode. ramharness's own names
    (`read-only`, `workspace-write`) are accepted too.
  - The files apply in order (home, home local, workspace, workspace local), and the last one
    that sets a mode wins. A workspace file is read only when the workspace is trusted.
  - `bypassPermissions` and `danger-full-access` are refused with a note. A settings file, which
    may come with a cloned repository, never turns every check off; full access needs the
    command-line flag. An unknown value is a note too, and the earlier file's mode stays.
  - The mode is where the session starts, not a ceiling. A client can switch it with
    `session/mode` as before.

## Consequences

- Claude Code settings files with these entries now work unchanged. The only exception is
  `bypassPermissions`, which is refused on purpose.
- A page that redirects to another host takes one more tool call to read.
- Tests:
  - `ram-policy` settings tests cover parsing, rejected forms, and decisions for allowed,
    look-alike and userinfo hosts and for whole-server rules.
  - `ram-server/tests/default_mode.rs` covers precedence, trust and the refusal of full
    access. Disabling the settings lookup makes it fail.
  - A `web.rs` test covers a cross-host redirect.
