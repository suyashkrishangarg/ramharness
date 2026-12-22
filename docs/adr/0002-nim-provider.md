# ADR 0002 — Add the NIM development provider preset

- **Status:** accepted
- **Date:** 24 October 2026
- **Checkpoint:** C0.4
- **Base:** Codex CLI `f970f4be6783428af0d39527102917a5305c71d7`
- **Depends on:** ADR 0001 (Chat Completions wire path)

## Context

ADR 0001 restored `wire_api = "chat"` so the engine can reach OpenAI-compatible
providers directly. C0.4 needs to exercise that wire against NVIDIA NIM, the
development provider: a text answer, a real tool call, streaming, usage and stop
reasons, with automatic fallback from Nemotron 3.5 Super to Lightning and no key
in any log.

NIM is development-only and Rules §7 forbids a translating gateway in the engine
path. Every developer should get the same endpoint, key variable and model IDs
without hand-writing a provider block, and the fork should reject `nim` as a
user-defined provider ID so the preset cannot be shadowed silently.

At the start of Phase 0, Super returned HTTP 500 on this account. It now answers
normally, so Super is the primary development model and Lightning is the
fallback.

## Decision

### Built-in `nim` provider preset

`model-provider-info/src/lib.rs` gains:

- `NIM_PROVIDER_ID = "nim"`, display name `NVIDIA NIM`.
- `NIM_BASE_URL = "https://integrate.api.nvidia.com/v1"`.
- `NIM_ENV_KEY = "NVIDIA_API_KEY"`.
- `NIM_NEMOTRON_3_5_SUPER_MODEL_ID = "nvidia/nemotron-3.5-super-vl-120b-a12b"`.
- `NIM_NEMOTRON_3_5_LIGHTNING_MODEL_ID = "nvidia/nemotron-3.5-lightning-30b-a3b"`.
- `create_nim_provider()` with `wire_api = ChatCompletions`,
  `requires_openai_auth = false`, no websockets and no hosted web search.

The preset is added to `built_in_model_providers()` and `nim` is added to
`RESERVED_MODEL_PROVIDER_IDS`. A config block named `[model_providers.nim]` now
fails with the existing clear "reserved built-in provider IDs" error instead of
being ignored or silently overriding the preset. A self-hosted NIM endpoint can
still be configured under a different provider ID with `wire_api = "chat"`.

### Bounded development retries

The preset sets `stream_max_retries = 2` and `stream_idle_timeout_ms = 60_000`
instead of the 5-minute default. NIM occasionally accepts a request and then
sends no SSE bytes; during C0.4 this produced a ~10-minute silent wait with the
default timeout. The idle timeout is measured on raw SSE reads, so reasoning
chunks keep a healthy stream alive. Two reconnects recover a transient NIM
hiccup without leaving a developer staring at a hung run.

### Health probe script

`scripts/nim-health.ps1` sends one small non-streaming Chat Completions request:

1. Probe Super.
2. Fall back to Lightning when Super is unavailable: HTTP 404, 408, 429, any
   5xx, or a network timeout.
3. Stop on 401/403 instead of falling back, because a bad key will not be fixed
   by another model.
4. Print the selected model, reply, `finish_reason` and usage; `-Json` emits the
   same data for scripting.
5. Exit `0` when a model answered, `1` when `NVIDIA_API_KEY` is missing, `2`
   when no model answered.

The script reads `NVIDIA_API_KEY` from the environment and dot-sources
`scripts/load-env.ps1` only when it is unset, so `.env.local` works locally
without putting the key on a command line. It never prints the key.

### Model metadata is deferred

`nvidia/nemotron-3.5-*` model IDs are not in Codex's model catalog. Runs log:

```
Model metadata for `nvidia/nemotron-3.5-super-vl-120b-a12b` not found.
Defaulting to fallback metadata; this can degrade performance and cause issues.
```

The turn still works. Context-window and compaction decisions use conservative
fallback metadata. Adding NIM model metadata belongs with the Phase 1 provider
seam, where model catalogs become a ramharness-owned surface, not a provider-specific
patch on top of the fork. This is an accepted C0.4 limitation, recorded here so
it is not mistaken for a silent success.

## Alternatives considered

- **Config-only NIM block, no fork preset.** Rejected: every developer would
  repeat the endpoint, key variable and model IDs; there would be no single
  source for the IDs and no reserved-ID protection. C0.4 was approved as a
  built-in preset.
- **A gateway in front of NIM.** Rejected by Rules §7. It would add a hop, a
  second failure domain and a translation layer that hides wire bugs.
- **Add NIM model metadata in this checkpoint.** Deferred: it needs the model
  catalog surface that C1 owns. The warning is visible, and the dev models work.
- **Keep Codex's default 5-minute idle timeout and 5 retries.** Rejected after a
  real run stalled silently for 10 minutes. A development provider should fail
  fast and retry a bounded number of times.
- **Make Lightning the default and Super opt-in.** Rejected: Super is healthy
  now and is the stronger model; the health probe and bounded retries handle
  transient unavailability.

## Consequences

- With `NVIDIA_API_KEY` set, this is enough to run NIM through the Chat wire:

  ```toml
  model = "nvidia/nemotron-3.5-super-vl-120b-a12b"
  model_provider = "nim"
  ```

- The health probe is a repeatable, key-safe check that answers "is NIM usable
  right now, and which model should I use?" in one command.
- NIM remains development-only. Production providers and the Responses path are
  untouched; no sandbox, tool, protocol or policy code changed.
- Transient NIM stream stalls remain possible. They are bounded by two reconnects
  and a 60-second idle timeout, then surface as an error instead of a hang.
- Reasoning deltas are still ignored on the Chat wire (an ADR 0001 follow-up).
  They consume output tokens and arrive as stream activity, but they are not
  surfaced as text; tool calls and final text are unaffected.

## Verification

All commands run from `vendor\codex\codex-rs` unless noted.

| Check | Result |
| --- | --- |
| `codex-model-provider-info` tests | exit 0: 38 passed, 0 failed (new preset test included) |
| `codex-config` lib tests | exit 0: 377 passed, 0 failed (new reserved-ID test included) |
| `codex-core` targeted config and schema tests | exit 0: GCP transport override and `config_schema_matches_fixture` pass |
| `codex-core` full lib | 2693 passed, 3 failed, 3 ignored — the same environment failures as C0.2/C0.3 |
| `cargo build --package codex-cli` | exit 0 |
| Real NIM text run (`nim` preset, Super) | exit 0: last message `nim-c04-ready`; usage 7157 in / 28 out / 20 reasoning |
| Real NIM tool run (`nim` preset, Super) | `exec_command` executed `echo c04-nim-tool` (exit 0, output `c04-nim-tool`), final message `c04-nim-tool`; usage 14414 in / 82 out / 42 reasoning |
| Streaming and stop reasons | logging proxy trace: turn 1 `finish_reason: tool_calls`, usage 7163/60/7223; turn 2 `finish_reason: stop`, usage 7257/42/7299; `[DONE]` on both |
| Super 500 fallback | local mock returned HTTP 500 for Super and HTTP 200 for Lightning; script selected Lightning, reply `lightning fallback ok`, usage 24/5/29 |
| Key hygiene | 7,892 temp files and 46 repo files scanned for the key: no match; `.env.local` gitignored and untracked |

The real health probe against Super returned HTTP 200 in 0.66s with
`finish_reason: stop` and usage 24/34/58.

The first direct tool run hit a clean NIM stream close on the follow-up turn and
then the old 5-minute idle timeout before the preset gained a bound. After the
change, one run timed out at 60s and succeeded on the first reconnect in 64.4s.
The proxy trace above is from a separate run that completed in 6.1s and is the
evidence for stream framing, finish reasons and usage chunks.

Evidence lives under `%TEMP%\opencode\c04-*` and is test scaffolding, not part
of the repo.

## Addendum, 18 December 2026: response and idle timeouts

In a Lab run, six sessions hung for the full 300 s because NIM either sent no response headers or
went silent mid-stream. `send()` had no timeout, and the per-chunk idle timeout was 300 s for
every endpoint.

- The wait for response headers now has the same timeout as each chunk. When it runs out, the
  attempt is retried, like a connection error.
- The default timeout depends on the endpoint:
  - 300 s for loopback, unspecified and private-network hosts, where a local model can think for
    minutes before its first token;
  - 90 s for every other host, where silence that long means a stall or a queue.
- A stream that stops after partial output is still not retried, as before.
- The text-only `OpenAiCompatibleProvider` got the same header timeout.
- Unit test: `local_endpoints_wait_longer_than_cloud_ones`.

## Addendum, 23 December 2026: silence within an answer

The 90 s above now hold only until an answer begins. NIM sends some models' tool calls whole: a
21 KB file in one call was 51 s of silence (Nemotron 3.5 Super VL and Lightning; Nemotron 3 Ultra
streams them). At 90 s ramharness gave such calls up and asked again, twice. So:

- nothing at all for 90 s (300 s on this computer or network): ask again;
- silence within an answer: 300 s;
- lines that keep the connection open, such as OpenRouter's `: OPENROUTER PROCESSING`, count as a
  sign of life for up to 10 minutes;
- TCP and HTTP/2 keep-alives find a connection that is really gone.

`ram-agent/src/patience.rs`, tested in `ram-agent/tests/patience.rs`.
