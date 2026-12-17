# ADR 0031: Prompt caching

Status: accepted, 18 December 2026

## Context

In the Lab's Super VL runs, 84% of input tokens were the first call's context resent at each
step (ADR 0030). Providers that cache a repeated prompt start charge 10–25% for it and answer
sooner. Caching needs the start of each request to be byte-identical to the previous one.

## Findings

- **Gemini caches implicitly, and our client reads it.** Three identical 13,778-token
  requests to `gemini-3.5-flash-lite` through its OpenAI endpoint reported
  `prompt_tokens_details.cached_tokens` of 0, then 10,213, then 10,213. The client already
  read this field.
- **NIM reports no caching** on any call in the Lab traces.
- **The prefix is stable within a turn.** The replay tests already require each request to
  equal a fresh loop's `initial_messages()` plus logged events. The system prompt has no
  date or clock. The step meter goes after the newest tool output, at the end of the
  request.
- **What rewrites the prefix:**
  - clearing old tool outputs;
  - compaction;
  - loading a deferred tool, because the tool list changes.

  Compaction is rare and replaces much of the context. Clearing could happen at every step
  once a session passed the threshold, freeing one more aged output each time and missing
  the cache at each step.

## Decision

1. **Clear in batches.** A clearing happens only when it frees at least 5% of the context
   window (`CLEAR_AT_LEAST_SHARE`, `worth_clearing`), as Anthropic's context editing does with
   `clear_at_least`. Compaction is still the backstop when nothing large enough is clearable.
2. **Read every cache counter.**
   - `prompt_tokens_details.cached_tokens` (OpenAI, Gemini);
   - `prompt_cache_hit_tokens` (DeepSeek, new);
   - `timings.cache_n` (raminfer, llama.cpp).

   Hits appear in `model.call` events (`cached_input_tokens`) and in the step meter.
3. **Breakpoints where caching is explicit.** Anthropic and Gemini models behind OpenRouter
   cache only at `cache_control` breakpoints. For them (`needs_cache_breakpoints`), the
   system message and the newest message become text parts carrying
   `cache_control: {"type": "ephemeral"}`. The next call then reads everything up to the
   previous call's end. That uses two of Anthropic's four breakpoints. Every other route
   sends plain string content, as before.

## Not done

- A native Anthropic API client. Anthropic's OpenAI-compatible endpoint does not take
  `cache_control`; Claude models are reached through OpenRouter.
- OpenAI's `prompt_cache_key`: OpenAI caches without it. Without an OpenAI key here, it could
  not be measured.

## Verification

- Unit tests:
  - `deepseek_cache_hits_are_read`;
  - `openrouter_claude_and_gemini_get_cache_breakpoints`, which checks the marked system and
    tool messages and that other routes are unchanged;
  - `clearing_waits_until_it_frees_a_twentieth_of_the_window`.

  The clearing replay tests (`cleared_tool_outputs_are_logged_and_replayed_identically`,
  `forget_clears_older_outputs_and_replays_identically`) still pass.
- The Gemini measurement above is live.
- **Not verified live:** the OpenRouter breakpoints. OpenRouter lists no free Claude or Gemini
  model (473 models checked). A paid check needs the owner's approval.
- In the Lab traces, clearing fired 8 times in about 4,500 calls. The batch rule matters for
  long sessions more than for Lab tasks.
