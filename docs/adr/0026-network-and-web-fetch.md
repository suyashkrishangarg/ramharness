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

## Addendum: `web_search` (2026-12-18)

The "no web search" decision above is reversed: Claude Code has `WebSearch`, and an
MCP server is one more thing to install. `web_search` (`ram-server::web_search`) is
on in the same sessions as `web_fetch` and follows the same rules: class `browser`,
`network_off` in a closed session, results wrapped as untrusted data.

- **Backends, keyless first.** DuckDuckGo's HTML endpoint by default (the `uddg`
  redirect is decoded to the real URL; ads are skipped). `BRAVE_SEARCH_API_KEY`
  selects the Brave Search API; `RAMHARNESS_SEARXNG_URL` a SearXNG instance. A
  captcha or HTTP error answers `search_failed` and names those two options.
  *Changed 24 December 2026:* DuckDuckGo refused 12 of 14 searches in one evening's
  chats with a captcha. Exa's public MCP endpoint (made for agents, no key) is now
  asked first and DuckDuckGo second. The search words go to Exa, nothing else does.
  *Changed again the same day,* at the owner's request: services with a key (TinyFish,
  Jina, Tavily) and Firecrawl come after the two free ones. Two empty answers end the
  search, since the others may count each one. Whoever chose Brave or SearXNG still has
  their words sent only there, and `RAMHARNESS_SEARCH` sets any other order. What a
  service writes in an error is not shown to the model: Firecrawl's asks agents to
  sign up.
- **Domain filters** are applied to the results (subdomains match); one allowed
  domain is also sent as `site:` so the backend fills the page with it.
- **Deferred.** Claude Code defers `WebSearch`; so does ramharness (ADR 0030).
- **Tests:** the DuckDuckGo parser on real markup, domain matching, the JSON
  backends, a closed session, and a local mock server that checks the request and
  the filtered, untrusted output.
- **Live (NIM Super VL, `--allow-network`):** asked for the latest stable Rust, the
  model called `web_search` once, then `web_fetch` on two results, and answered
  with the version and its source. The same run found a `web_fetch` panic: entity
  decoding cut a 12-byte window inside a multi-byte character (`’` on
  doc.rust-lang.org). The window now ends on a character boundary; a regression
  test covers it, and the page reads correctly.

## Addendum: pages that need JavaScript (2026-12-24)

`web_fetch` got almost no text from pages that build themselves in the browser. Such a page
(HTML with a script and under 400 characters of text) is now read with Jina Reader, which
opens it in a browser and needs no key (`ram-server::reader`).

- **What leaves the computer:** the page's address. Not sent: an address that is not https, has
  no public host name, was answered by a private, loopback or link-local machine, carries a
  password, or has a word such as `token`, `key=` or `sig` in its query or fragment. A secret in
  the path cannot be told apart from any other path. `RAMHARNESS_READER=off` turns it off.
- **Not a way past a refusal.** A 401, 403 or 429 stays an error, and an answer that is only a
  captcha is dropped. Tools that get round bot checks, such as cloudscraper, were considered and
  left out: they work against what a site has decided, and break whenever the check changes.
- **The permission** is the one for the page: the person allowed it to be read.
- **Tests:** the address rule, the unfinished-page rule, a captcha answer, and an ignored live
  test on a page that is empty without its script.
