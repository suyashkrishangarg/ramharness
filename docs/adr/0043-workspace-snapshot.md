# ADR 0043: A workspace snapshot in the system prompt

Status: Accepted, 19 December 2026

## Context

A turn's time is mostly model round trips. On Gemini 3.5 flash lite each step takes one to two
seconds, while tools take milliseconds: a measured run had `read`, `glob` and `edit` at about
3 ms each, a shell call at 83 ms and a checkpoint at 181 ms in a debug build. Models often spend
their first step or two on orientation (`glob *`, `git status`). Claude Code avoids this by giving
the date and a git status snapshot at session start.

## Decision

The standard profile's system prompt ends with a snapshot taken when the session starts
(`ram-agent/src/snapshot.rs`):

- today's date;
- the top-level entries, sorted, with folders marked `/`, at most 40 shown;
  `.git`, `node_modules`, `target`, `__pycache__`, `.venv` and `venv` are left out;
- in a trusted workspace only, git output:
  - the branch;
  - up to 20 `git status --porcelain` lines;
  - the last three commits.

The snapshot is taken once, so the prompt stays the same for the whole session and its cache
prefix holds. Rules for running git:

- **Trusted workspaces only.** A repository's config can name programs that git runs.
- **Settings turned off:** `core.fsmonitor` and `core.untrackedCache`. git also runs with
  `--no-optional-locks`.
- **Timeout:** each git command has 1.5 seconds, then is killed and left out.

Setting `RAMHARNESS_NO_SNAPSHOT=1` turns the snapshot off.

## Measurements

These are A/B runs on Gemini 3.5 flash lite in a six-file Python workspace, with the same prompt
and fresh state for each run.

| Task | Runs | Steps with | Steps without | Input tokens with | Input tokens without |
|---|---|---|---|---|---|
| Fix a bug, then run a check | 4 + 4 | 16 | 43 | 54k | 168k |
| Add docstrings | 4 + 4 | 36 | 37 | 137k | 138k |
| Find where a class is defined | 2 + 2 | 4 | 4 | 13k | 13k |
| **Total** | | **56** | **84** | **204k** | **319k** |

- **The bug fix:** 4 steps in every run with the snapshot. Without it, the model looked around and
  sometimes went on to rewrite the tests: 5 to 17 steps.
- **Docstrings:** no change. Its extra steps are test runs the model chose to make in both arms.
- **Sample size:** the sample is small and the model is noisy. The claim is fewer orientation
  steps, not a fixed percentage.

## Verified

- `snapshot::tests::entries_are_listed_sorted_with_folders_marked_and_noise_skipped`;
- `snapshot::tests::a_repository_shows_its_branch_changes_and_commits`, mutation-checked:
  skipping git fails it.

## Related finding: Gemini prompt caching

Gemini's OpenAI-compatible endpoint, which ramharness uses, does not report cache hits, so the
`[meter]` line shows `0 cached` on every step. The cache is still used:

- A 42,894-token prompt was sent through the compatible endpoint and then through the native
  `generateContent` endpoint. The native call reported 38,878 tokens cached, so the compatible
  call had filled the cache.
- Repeated calls on the compatible endpoint were no slower than on the native one: 1.3 s against
  1.5 to 1.7 s.

A native Gemini client would correct the meter but not the speed, so none was built.

## Addendum, 21 December 2026: the date, spelled out

The snapshot's `- Date: 2026-12-21` was in the prompt (checked in the request sent by `serve` with
the desktop's arguments), yet Nemotron 3.5 Super answered "Wednesday, July 22, 2026". The line is
now `- Today is Monday, December 21, 2026 (local time 22:42, UTC+05:30). Use this date, not one
from training data.` It names the weekday, the local time and the offset from UTC, so the model
has nothing to work out, and it says plainly which date to trust. It is still taken once, when the
session starts.
