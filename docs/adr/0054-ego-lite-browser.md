# ADR 0054: A browser tool on ego lite

Status: Accepted, 21 December 2026.

## Context

ramharness could read pages (`web_fetch`) and, through the Playwright connector, drive a fresh
browser. It could not use the user's own browser, where they are signed in, and the Playwright
browser starts empty each time. The owner asked for [ego lite](https://github.com/citrolabs/ego-lite)
(MIT): a Chromium browser made for agents, on Windows and macOS (Linux is on its roadmap).

ego lite is not an MCP server. Its CLI, `ego-browser`, prints a usage guide (`ego-browser skill`)
and runs a JavaScript script against the browser (`ego-browser nodejs`, the script on stdin). The
guide is the authority on the script API, which changes between versions. Task Spaces keep a
task's pages across calls, by id. The browser has to start outside any sandbox; its own docs ask
other agents for full access for that reason (https://lite.ego.app/document/en/docs/quick-start).

## Decision

- **A `browser` tool** (`ram-server/src/browser.rs`), offered only with `--browser` (`run`,
  `chat`, `serve`; the desktop app's Settings → Browser), and only to the main agent.
  - `{"guide": true}` returns `ego-browser skill`'s output, kept for the session.
  - `{"script": "..."}` runs `ego-browser nodejs` with the script on stdin, for at most five
    minutes, and returns what it printed. A non-zero exit is a failed call.
  - The tool's description tells the model to read the guide first and to resume one Space per
    task. It does not restate the API.
- **Outside the sandbox, inside the policy.** The call runs on the host, as `computer` does
  (ADR 0048). It is policy class `Browser`, like `web_fetch`: asked in read-only and
  workspace-write modes, allowed by a rule (`browser`) or by full access. Without a permission
  mode, the session's network switch decides, so `--browser` alone does nothing without
  `--allow-network`. Managed policy can turn it off with the `browser` feature.
- **Output is untrusted.** It is wrapped in `<page-content untrusted="true">`, and cut at
  60,000 characters.
- **Finding the program.** `RAMHARNESS_EGO_BROWSER`, else `ego-browser` on PATH (ego lite's
  onboarding puts it there). Missing, an outdated version without a guide, or no network each
  give an error with a remedy.
- **Installing ego lite stays the user's step.** Its installer needs administrator approval on
  Windows and is a third-party download, so ramharness does not run it.

## Consequences

- The model can use sites the user is signed in to. That is the point, and the risk: every call
  is asked about unless the user allows it, and only the main agent has the tool.
- The guide costs context once per session, when the model asks for it.
- No screenshots come back yet: `page.snapshot()` returns text. A vision model can still be
  shown a saved image with `view_image`.

## Verification

- Unit tests with a stand-in `ego-browser`: the guide, a script's output wrapped as page content,
  a failing script as a failed call, and the closed-network, missing-program and bad-argument
  errors.
- **Live** with NIM against the stand-in: asked for example.com's title, the model called
  `browser {"guide": true}`, then sent a `taskSpace`/`page.goto`/`page.title` script, which
  arrived on stdin, and answered with the title.
- Not yet run against the real ego lite app, which is not installed on the test machine.
