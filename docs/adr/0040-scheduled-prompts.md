# ADR 0040 — Scheduled prompts

**Version:** 1.0
**Date:** 18 December 2026
**Status:** Accepted (owner direction: every Claude Code and Cowork feature, and better)
**Owner:** Suyash

## Context

Claude Code lets the model schedule work for later:
- CronCreate, CronList and CronDelete schedule a prompt at cron times;
- `/loop` uses one-shot wakeups to pace itself;
- Cowork has scheduled tasks.

ramharness had no way to say "check this again in ten minutes" or "every weekday at nine".

## Decision

- **Tools** (`ram-agent::schedule`), offered in `serve` sessions and never in subagents:
  - `cron_create {prompt, cron?, recurring?, delay_seconds?}`. `cron` is five fields in local time
    (`minute hour day-of-month month day-of-week`), with `*`, numbers, ranges, steps and lists, and
    Sunday as 0 or 7. When day-of-month and day-of-week are both set, either may match, as in
    cron. `recurring` defaults to true. `delay_seconds` (1 s to 7 days) fires once instead.
  - `cron_list` shows each job's id, schedule and next time; `cron_delete {id}` cancels one.
- **Firing.** Each session has a timer in the server that looks for due jobs once a second. Each due
  job is submitted as an ordinary turn whose prompt is `[scheduled job-N] <prompt>`:
  - the log has it and a replay reads it (rule: model-visible iff logged);
  - it goes through the same policy, hooks and approvals as any turn;
  - its events are broadcast to the session's attached clients.

  A job that came due while a turn was running fires once when it can, not once per missed time.
- **Lifetime.** Jobs live while the session is open in its `serve` process, as Claude Code's
  session-scoped tasks do:
  - a recurring job ends 7 days after it was made;
  - a session holds at most 50 jobs;
  - `session/end` drops the session's jobs, and the timer stops with the session.
- **`run`** does not offer the tools: its process ends with the turn, so nothing could fire.

## Consequences

- A long-running `serve` session (a UI, an IDE, the web client) can check CI, poll a deploy, send a
  daily summary or pace a loop without a client keeping time.
- **Still open:** schedules that outlive the process (persisted and reloaded on resume), and
  Cowork-style scheduled tasks that start a new session.

## Verification

- **Unit tests:**
  - `cron_fields_steps_ranges_and_lists` covers steps, ranges, lists, month ends, 29 February,
    Sunday as 7, and day-of-month or day-of-week;
  - `bad_cron_is_refused_with_the_reason`;
  - `due_jobs_fire_once_and_recurring_ones_move_on_until_their_lifetime_ends`;
  - `delete_and_limits`.
- **Integration test:** in `a_scheduled_prompt_runs_as_its_own_turn_and_clients_see_it`, a model
  schedules a one-second wakeup and the server runs it as its own turn, which an attached client
  sees. It is mutation-checked: without the timer, it times out.
- **Live:** `serve --stdio` with Gemini 3.5 flash lite. The model scheduled a 10 s job and replied
  "scheduled". The job fired as `[scheduled job-1] …` and created the file it asked for.
