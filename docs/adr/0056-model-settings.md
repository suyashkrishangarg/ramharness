# ADR 0056: Every setting a model takes

Status: Accepted, 22 December 2026.

## Context

The apps let you choose a model and little else. Providers take many more settings, they differ
from one provider to the next, and new models arrive every week.

## Decision

- **One table.** `ram-agent/src/sampling.rs` lists each setting once: its name, a short label and
  help text, its kind and range, and the providers that take it. The list: effort, temperature,
  thinking budget, top_p, top_k, min_p, the frequency, presence and repetition penalties,
  max_tokens, stop, seed, verbosity, service tier and parallel tool calls. An app draws its
  controls from this table, so a new row needs no work in an app.
- **Nothing is sent unless it was set.** An unset value is the model's own default.
- **Any other name is passed on as given.** A provider can add a setting before this table knows it.
  Names that would change what the engine itself sends (`model`, `messages`, `tools`, `stream` and
  the like) are refused.
- **A refused setting does not fail the turn.** When the provider's error names a setting, the
  engine drops it for that model, asks again, and lists it as ignored on `model.call`.
- **The model list says what each model takes.** `ramharness models --json` has `settings` per
  provider, and per model when the provider says (OpenRouter). It also passes on the date a model
  came out, unless the provider gives every model the same date.

Set them with `--set NAME=VALUE`, `/set NAME VALUE` in `chat` and the desktop app, the "All settings
for this model" page of the desktop's model picker, or `session/settings`.

The desktop app asks for the list when it starts, when its window comes back after half an hour, and
when the picker opens and the list is older than five minutes. Models that were not there before are
marked "New" for two weeks.

## Checked

On NVIDIA NIM with Nemotron 3.5 Super VL 120B (22 December 2026), every setting listed for `nim` was
accepted except `min_p`, which that model refuses by name. `tests/settings.rs` covers a refused
setting being dropped and staying dropped.
