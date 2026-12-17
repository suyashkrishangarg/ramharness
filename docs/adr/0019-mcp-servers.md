# ADR 0019 — MCP servers as agent tools

**Version:** 1.0
**Date:** 16 December 2026
**Status:** Accepted (owner direction: Claude Code features, MCP management)
**Owner:** Suyash

## Context

MCP is how users plug tools into Claude Code, Codex, Cursor and Claude Desktop, and they share
one configuration shape (`mcpServers`). The fork's `codex-rmcp-client` is bound to Codex
internals (its API crate, exec-server, keyring, network proxy); using it would pull the fork
into the seam-kernel crates.

## Decision

- **`ram-agent::external::ExternalTools`.** A small trait for tools served outside the
  dispatcher: `schemas()` (async, once per turn, so sources connect lazily), `handles(name)` and
  `call(name, arguments)`. The loop treats these calls like its own: policy with class `Mcp`
  (`PolicyRequest::new(..., ToolClass::Mcp)`), the checkpoint before the turn's first change, a
  durable `tool.started` before the call, a 120 s timeout, results logged in call order. Calls
  in one step run concurrently.
- **`ram-mcp`**, on the `rmcp` SDK the workspace already pins (no new download). Configuration
  in the common shape, `{"mcpServers": {"name": {"command", "args", "env"}}}`, from
  `<workspace>/.ramharness/mcp.json` and `<workspace>/.mcp.json` (read only when the workspace is
  trusted: a project file that starts programs is executable project configuration, ADR 0010)
  and `~/.ramharness/mcp.json`; the first definition of a name wins. Servers start on the first
  turn, in parallel, each within 30 s; one that fails is reported on stderr and left out. Tools
  are offered as `mcp__<server>__<tool>`, cut to 64 characters. On Windows, `npx`-style `.cmd`
  shims are found through `PATHEXT`. Servers stop when the session's agent is dropped.
- MCP server processes run outside the tool sandbox, as in Claude Code and Codex: the user
  chose to install them. Their calls still pass the permission policy.

## Evidence

Unit tests: configuration precedence, trust gating, skipped entries (HTTP, bad names), tool-name
rules. Integration test `tools_are_listed_called_and_errors_reported` against a stdio server
written without an SDK (`tests/fixtures/notes_server.py`): tools listed, a call answered, an
`isError` result returned as a failed call, an unknown tool refused, and a server whose program
does not exist skipped without failing the others.

Live (16 December 2026), workspace `.mcp.json` with the notes server, prompt "What is the
release code of project alpha?", whose answer exists only in the server:

| Model | MCP call | Answer |
| --- | --- | --- |
| NIM `qwen/qwen4-35b-a3b` | `mcp__notes__lookup_code {"project":"alpha"}` | `ALPHA-7731` |
| raminfer Qwen3.5-2B Q8_0 | `mcp__notes__lookup_code {"project":"alpha"}` | `The release code of project alpha is ALPHA-7731.` |

No server process was left running after either session.

## Open

- Resources and prompts; per-server tool allow-lists. (`ramharness mcp` lists the servers, and `mcp add`/`mcp remove` edit `~/.ramharness/mcp.json`; both added 17 December 2026.)
- A deferred tool list when servers offer many tools (search, then load), as Claude Code does.

## Addendum: HTTP servers (17 December 2026)

- **Config.** An entry with `url` (and optionally `"type": "http"`) is a Streamable HTTP server:

  ```json
  { "type": "http", "url": "https://example.com/mcp",
    "headers": { "Authorization": "Bearer ${DOCS_TOKEN}" } }
  ```

- **Headers.** `${NAME}` in a header value is read from the environment when the session starts,
  so tokens stay out of the file. If the variable is unset, the entry is skipped with the name
  given.
- **URL.** It must be `https://`; plain `http://` is accepted only for localhost, because headers
  and tool calls would otherwise cross the network unencrypted.
- **Not supported.** `"type": "sse"` (the deprecated transport) is skipped with a reason.
- **Trust.** HTTP entries follow the same rule as stdio ones: a workspace file is read only in a
  trusted workspace.
- **Listing.** `ramharness mcp` lists the servers a run would start, and the entries it would
  skip. It prints header and env names, never their values.
- **Evidence.** The integration test `an_http_server_gets_its_headers_with_env_expanded` runs a
  Python Streamable HTTP server: it lists the tool, calls it, and checks that the server received
  the expanded `Authorization` header. `http_entries_are_checked_when_read` covers the plain-http,
  SSE and unset-variable refusals.


## Addendum (17 December 2026): resources and prompts

- **Resources.**
  - **When they appear.** A server that declares the `resources` capability adds two tools to
    the session: `list_mcp_resources` (optional `server`) and `read_mcp_resource` (`server`,
    `uri`).
  - **What they return:**
    - the list gives each resource's URI, name, type and description, at most 200 per server;
    - a read returns text contents, up to 100 000 characters;
    - binary contents are named but not shown.
  - **Policy class `read-only`.** Listing and reading only read, so read-only permission modes
    allow them and plan mode keeps them. A server's own tools stay class `mcp`.
- **Prompts.**
  - **How they are called.** A server's prompts are slash commands:
    `/mcp__<server>__<prompt> words…`. The words fill the prompt's declared arguments in order,
    and the last argument takes the rest.
  - **How they reach the model.** The loop asks the hub through `ExternalTools::expand_prompt`
    and logs the result as a `context.note` (`mcp_prompt`), so a resumed session sees the same
    text. A failure is logged as a note too, and the turn goes on.
- **Evidence:**
  - `resources_are_listed_and_read` (fixture server with `NOTES_RESOURCES=1`) covers the list,
    a text read, a binary read, a server without resources and a missing URI, as well as
    prompt expansion and an unknown prompt;
  - `prompt_words_fill_named_arguments_in_order`.
  - **Live on NIM Super VL:**
    - "What do the alpha release notes say?" called `list_mcp_resources` and then
      `read_mcp_resource`, and answered "alpha 7.7: faster builds";
    - `/mcp__notes__review geo.py correctness` logged the note "Review geo.py, focusing on
      correctness." and the model reviewed the file.

## Addendum (17 December 2026): OAuth, and HTTPS that works

- **HTTPS was broken.** rmcp's HTTP client is reqwest 0.13, and rmcp turns on no TLS feature.
  Cargo.lock showed reqwest 0.13.4 with no TLS crate among its dependencies, so no `https://`
  server could connect, and every remote MCP server is one. `ram-mcp` now enables reqwest's
  `rustls` feature. It uses aws-lc, which the workspace already builds, so no new crates were
  needed. Native TLS was tried first and refused: the locked `native-tls` is older than
  reqwest 0.13 accepts.
- **OAuth through rmcp's `auth` feature.** It covers the MCP authorization spec:
  - discovery from the 401 `WWW-Authenticate` challenge (protected resource metadata, then
    authorization server metadata);
  - dynamic client registration;
  - PKCE (S256) and the `resource` parameter;
  - token exchange and refresh.
- **What ramharness adds** (`ram-mcp/src/auth.rs`):
  - **Token store.** A `FileStore` keeps one JSON file per server URL (a SHA-256 prefix of
    the URL) in `~/.ramharness/mcp-auth`. The file holds its URL, and a file copied to
    another URL's name is ignored. It is written atomically, and with mode 0600 on Unix.
  - **Login.** `mcp login` probes the server first: one that answers without a challenge
    needs no sign-in. Otherwise it listens on `127.0.0.1:<free port>/callback`, opens the
    browser and exchanges the code.
  - **Sessions.** A server with saved tokens is reached through rmcp's `AuthClient`, which
    adds the bearer token and refreshes it when it is near expiry.
  - **Failures.** A server that needs a sign-in fails to start with "run `ramharness mcp
    login NAME`". The hub now remembers why each server failed and gives that reason to a
    call to one of its tools.
- **Not done:**
  - the OS keychain: tokens are in a file, as Claude Code keeps them on Windows and Linux;
  - a sign-in started from `serve` clients;
  - step-up scope upgrades.
- **Evidence:**
  - `ram-mcp/tests/oauth.rs` runs a Python fixture: an MCP server with its own authorization
    server that checks PKCE, the registered redirect and `resource`, and issues 5-second
    tokens. Before login, the call says to sign in. `login` registers, authorizes through a
    scripted browser and saves `tok-1`. The hub then refreshes to `tok-2` and the tool sees
    `Bearer tok-2`.
  - Unit tests cover parsing the redirect and keeping tokens per URL; a CLI test covers
    `mcp logout` and login refusals.
  - **Live:** with DeepWiki (`https://mcp.deepwiki.com/mcp`) and Notion (OAuth) configured,
    a NIM Super VL run listed DeepWiki's three tools. Notion was skipped with "run
    `ramharness mcp login notion`". No client was registered with Notion.

## Addendum (18 December 2026): sign-in from serve clients; tokens sealed with DPAPI

- **Serve.** `mcp/list`, `mcp/login` and `mcp/logout` (docs/server.md). `mcp/login`
  runs the same `auth::login` as the CLI. Its `open` callback sends the address to
  the client as an `mcp/authorize` notification, instead of starting a browser on
  the server. The loopback redirect means the browser must run where `serve` runs,
  as with the CLI. Servers are discovered with the server's own workspace and trust
  decision, so an untrusted workspace's `.mcp.json` is not listed.
- **Token sealing.** Claude Code uses the Keychain on macOS and a plain file on
  Windows and Linux. ramharness now encrypts the secret part of each token file with
  DPAPI on Windows (`ram-mcp/src/protect.rs`):
  - `CryptProtectData` with an application entropy;
  - the file keeps its `url` in clear for the copied-file check, and `sealed` as hex;
  - another Windows user, or a copy on another machine, cannot open it.

  The Credential Manager was not used: it caps a secret at 2,560 bytes, and a token
  set with its client registration can exceed that. A file from before sealing is
  read once and rewritten sealed. On Unix the file stays mode 0600. No new crate was
  needed: one more `windows-sys` feature.
- **Tests:**
  - `protect` unit tests: round trip, no plaintext, a changed byte fails, hex;
  - `ram-mcp/tests/oauth.rs`: the token file no longer contains `tok-1` on Windows, it
    loads through the store, and the hub still refreshes to `tok-2`; a legacy plaintext
    file loads and is rewritten sealed;
  - `ram-server/tests/mcp_signin.rs`: `mcp/list` shows the HTTP and stdio servers,
    unsigned; stdio and unknown names are refused; `mcp/login` sends exactly one
    `mcp/authorize` with a PKCE address; a scripted browser follows it and the
    request answers `signed_in`; `mcp/list` then shows `signed_in: true`; `mcp/logout`
    answers `true`, then `false`.
- **Still open:** step-up scope upgrades. A sign-in for a remote `serve` client
  would need a redirect the client can reach.
