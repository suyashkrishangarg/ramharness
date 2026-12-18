# ADR 0042 — Connector directory

**Version:** 1.0
**Date:** 19 December 2026
**Status:** Accepted (owner direction: every Claude Code and Cowork feature, and better)
**Owner:** Suyash

## Context

Cowork has a connector directory: a list of services to turn on by name. ramharness could
already load any MCP server (`mcp.json`, `ramharness mcp add`, OAuth with `mcp login`). A user
still had to know each server's URL or package, and whether it needed a sign-in.

## Decision

- **A compiled-in catalog,** `ram-mcp/src/connectors.json`, read by `ram_mcp::directory`. Each
  entry has:
  - a name, a title, a category and a description;
  - a Streamable HTTP `url`, or a stdio `command` and `args`, where `{path}` is filled in;
  - the program it `requires` (`npx`, `uvx`);
  - `auth`: `oauth` or `none`;
  - an optional note;
  - the provider's `docs` link.
- **The first entries.** Each one was checked against the provider's own documentation on
  19 December 2026:
  - hosted, with OAuth: GitHub (`https://api.githubcopilot.com/mcp/`), Notion, Linear, Sentry
    and Hugging Face;
  - hosted, open: Context7;
  - local: Playwright (browser control), and the official reference servers filesystem, memory,
    fetch and git.
  - Stripe was left out, because sources disagreed on how it signs in.
- **CLI:**
  - `ramharness connectors [--json]` lists the catalog and marks entries already loaded.
  - `connectors show NAME` gives the endpoint or command, the sign-in, the needed program (found
    on PATH or not), notes and docs.
  - `connectors add NAME [--path DIR]` writes an ordinary `mcpServers` entry through the same
    checks as `mcp add`, then says what comes next (for example
    `ramharness mcp login linear`).
  - `connectors remove NAME` takes the entry out.
- After adding, nothing marks a connector as special: it is an MCP server like any other.

## Consequences

- Turning on a common service is one command, and the user never types a URL.
- The catalog can go stale. Each entry keeps its docs link, and the unit test holds every entry
  to `https`, one transport and a known auth kind.
- Playwright makes the directory a route to browser use (one of Cowork's features), with no code
  in ramharness itself.

## Verified

- **Unit tests:** `the_catalog_parses_and_every_entry_is_complete` and
  `entries_are_mcp_servers_entries_with_the_path_filled_in`.
- **CLI test:** `connectors_are_listed_added_by_name_and_marked_added` covers listing, add,
  the refusal without `--path`, an unknown name, the file contents, the added marks, remove and
  show. It is mutation-checked: with the mark always false, it fails.
- **By hand:** the same commands in a temporary home printed the list, details, the `--path`
  refusal and the OAuth hint.
- **Not run live:** a model using a connector. Auto mode blocked downloading a connector's
  package and fetching an outside site. The entries are ordinary `mcpServers` entries, which
  the MCP tests already cover.
