# ADR 0026 — Network switch and `web_fetch`

**Version:** 1.0
**Date:** 17 December 2026
**Status:** Accepted (owner direction: every Claude Code feature, and better)
**Owner:** Suyash

## Context

Claude Code has WebFetch: the model reads a URL it was given, or a documentation page it
needs. Until now ramharness had no such tool. The shell could not stand in for one either,
because the sandbox's network mode was `deny` and no flag turned it on. A model that needed
a page had no way to get it, and a user who wanted `npm install` or `cargo fetch` inside a
session had no switch to allow it.

## Decision

- **One switch, `--allow-network`**, on `run`, `exec` and `serve`. It is off by default.
  - When on, the sandbox policy's network mode becomes `allow` for shell commands.
  - It also turns `web_fetch` on.
  - There is no workspace setting for it: a repository must not be able to open the network
    for itself.
- **`web_fetch` is an external tool of the standard profile** (`ram-server::web`):
  - Inputs: `url`, plus optional `offset` and `max_chars` (default 20 000, at most 100 000).
  - The tool is always listed, so the model learns it exists. When the session is closed it
    answers `network_off: …` and fetches nothing.
  - It is open when `--allow-network` is given, or when the session has a permission mode. In
    that case the call goes through the policy as class `browser`:
    - `read-only` and `workspace-write` ask before each fetch;
    - `danger-full-access` or an allow rule lets it through.
- **What is fetched:**
  - Only `https://`, plus `http://` on localhost, `127.0.0.1` and `[::1]`.
  - Redirects are followed by hand, at most five, and every hop is checked by the same rule.
    A redirect therefore cannot move a fetch to plain http or to `file:`.
  - The body is read up to 5 MiB; anything past that is cut, and the result says so.
  - Content that is not text (images, PDFs, archives) is refused with `unsupported:`.
- **What the model sees:**
  - HTML is turned into text by a small converter, not a full parser:
    - script, style, head, svg, iframe and similar elements are dropped;
    - block elements start new lines;
    - headings become `#` lines and list items become `- ` lines;
    - links keep their URL, as `text (url)`;
    - table cells are separated by ` | `;
    - `<pre>` keeps its whitespace;
    - entities are decoded.
  - The page title is kept as its first line.
  - The page is wrapped in `<page-content untrusted="true">`; the title is inside the wrapper
    because the page controls it.
  - Long pages come in parts. The header gives the character range and how to read on.

## Why not more

- **No summarizing model call inside the tool.** Claude Code runs the page through a small
  model with the caller's prompt. Here that would add a second provider call per fetch,
  whose cost and latency the user cannot see. Paging keeps the agent in control, and
  compaction (ADR 0012) removes old pages from context.
- **No web search.** Search needs a provider and an API key. That is a separate decision.
  An MCP search server already works (ADR 0019).
- **No JavaScript rendering.** Pages that are empty without scripts come back short. A
  browser tool is the answer for those, not a headless engine in the harness.

## Verification

- Unit tests in `ram-server::web`:
  - the HTML converter on headings, lists, links, tables, `<pre>`, entities and comments;
  - the title;
  - the URL rule;
  - paging;
  - a closed session refusing without any network call;
  - a local server whose redirect is followed to a page that is read.
- Live: `ramharness run --provider nim --model nvidia/nemotron-3.5-super-vl-120b-a12b
  --allow-network "Use web_fetch to read https://example.com …"` called the tool once. The
  model answered from the fetched text in two model calls, 6 781 tokens.
