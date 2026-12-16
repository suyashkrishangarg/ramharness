# ADR 0025 — The routing file

**Version:** 1.0
**Date:** 17 December 2026
**Status:** Accepted (owner direction: local and cloud models with routing, and a variant per model)
**Owner:** Suyash

## Context

Routing so far lived only in flags: `--provider`, `--model`, `--fallback`, `--summarizer`,
`--escalate-to` and `--variant` (ADRs 0017 and 0024). The evolve loop now writes a variant per
model (`harness/reports/variants/{bolt,gemini,2b}.json`), and each variant helps only the model
it was trained on: on Qwen 4, Bolt's variant cost 11% more tokens than no variant, while
Gemini's saved 12% (ADR 0024). A user who switches models has to remember which variant goes
with which model and retype every routing flag. That is error-prone, and an error here silently
costs tokens.

## Decision

- **One file, `ramharness.routing.v1`** (`ram-server::routing_config`):
  - Fields: `default`, `fallbacks`, `summarizer`, `escalate_to` and `variants`
    (route → variant file). All are optional, and unknown fields are refused.
  - Every route is checked when the file loads, so a typo fails the run at once,
    with the file named, and does not wait for the fallback to be needed.
- **Where it is read from:**
  - `--routing FILE`, on `run`, `serve` and `exec`;
  - otherwise `<home>/.ramharness/routing.json`. `RAMHARNESS_USER_HOME` overrides the home
    folder, so Lab runs are hermetic.
  - **Never from a workspace.** A repository must not be able to choose which provider
    receives its code, just as it cannot add MCP servers or hooks.
- **Flags win field by field:**
  - `--provider` over `default`; `--fallback` over `fallbacks`; `--summarizer` and
    `--escalate-to` over their fields.
  - `--variant` over the file's variant.
  - When neither gives a provider: `run` and `serve` use echo, and `exec` uses raminfer, as
    before.
- **Variant lookup:**
  - The exact `provider:model` key first, then the bare `provider` key.
  - Paths are relative to the file's folder.
  - The variant loads and applies exactly like a `--variant` file. Its limits are checked on
    load, and tool names the profile lacks are refused when it is applied.
  - `serve` now applies a variant too, both from the file and from `--variant`.

## Consequences

- A user writes the routing once. Each model gets the variant the Lab promoted for it, which
  turns the per-model results of ADR 0024 into a default and stops them being a manual step.
- An existing command line behaves exactly as before: with no file, every flag means what it
  meant.
- The file only names routes, so keys stay in the environment.
- The per-turn router this file was meant to feed was measured and not built (ADR 0027): among cloud models, one strong model beat small-first escalation on both passes and tokens.

## Verification (17 December 2026)

- Unit tests (`routing_config`): validation, plus lookup of exact keys, bare providers and
  relative paths.
- A live CLI check, run with a temporary home folder:
  - a missing variant file is reported with its path;
  - an unknown provider in `default` is reported with the list of providers;
  - `default: "echo"` runs on echo with no `--provider`;
  - `~/.ramharness/routing.json` is found through `RAMHARNESS_USER_HOME`.
- `cargo test` passes for `ramharness-cli`, `ram-server` and `codex-exec`.
