# ADR 0060: Providers people add, effort levels, and plugins from elsewhere

Status: Accepted, 22 December 2026.

## Context

One "compatible" server could be set, through two environment variables. The model menu showed six
models at a time. Effort stopped at `high` for most providers, though many models take more. Plugins
had to be copied into place by hand.

## Decision

- **Providers.** `~/.ramharness/providers.json` names servers that speak the OpenAI Chat Completions
  API: address, title and models, never a key. A key comes from `RAMHARNESS_<NAME>_API_KEY`, or the
  variable the entry names. The desktop app keeps it in the credential store and hands it to the
  engine. An added provider counts as `compatible` for the settings it takes.
- **No model, no pretending.** `run` and `chat` start with the first provider that has a key. With
  none they say what to set up; the offline `echo` provider answers only when it is asked for. The
  desktop app does not offer it.
- **Effort.** The levels are `off`, `minimal`, `low`, `medium`, `high`, `xhigh` and `max`, and go to
  the provider as they are. OpenRouter says which a model takes, and the app shows those. When a
  model refuses `max`, `xhigh` or `minimal`, the next lower level is tried and remembered for the
  session. Refusals and rate limits that arrive inside a stream count like HTTP errors, as long as no
  text was shown yet.
- **Model menu.** A short menu (current, starred, last used, effort) and a window with every model by
  provider. Models that draw, speak or do other jobs are hidden until asked for.
- **Plugins.** `plugins add` takes a folder or a Git repository. `plugins look` lists what is inside
  first, with every hook command and server as written, and gives a fingerprint of the files; `add
  --seen` refuses other files. Links are not copied, and size is limited.
- **Long turns.** Every 30 steps the agent is told which files it edited so far, or that it edited
  none. Benchmark runs had spent 200 steps on test scripts without touching the project.

## Consequences

A provider's name is part of routes, so it cannot be a built-in name. Special handling for
prompt caching or reasoning formats does not apply to an added provider: it gets the plain protocol.
