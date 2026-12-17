# ADR 0034: `ask_user`, Claude Code's AskUserQuestion

Status: accepted, 18 December 2026

## Context

Claude Code lets the model ask the user one to four multiple-choice questions mid-turn
(AskUserQuestion). Without it, a model facing a decision that is truly the user's either guesses
or ends the turn to ask in prose, which loses the turn's momentum.

## Decision

- **Tool:** `ask_user` (`ram-agent/src/ask.rs`).
  - It has Claude Code's schema: `questions`, one to four, each with `question`, `header`,
    `options` (two to four `{label, description}`) and `multiSelect`.
  - The arguments are checked before anyone is asked.
  - The result reads `The user answered:\n- <question> -> <answer>`.
  - Without an answer, it tells the model to go on with its best judgement and say what it
    chose.
  - It skips the permission policy, because asking changes nothing.
  - The user may type their own answer instead of an option.
- **Offered only when someone can answer.** `Approver` gains `can_answer_questions()` and
  `question()`, which default to "no". Subagents never get the tool. Two approvers answer:
  - `TerminalApprover`: `run` on an interactive terminal (stdin is a TTY and `--json` is off).
    Options are numbered; the user types numbers, or text for their own answer (`pick`).
  - `ClientApprover`: `serve` sessions with client approvals. The question goes out as the
    notification `ask/question` `{session_id, question_id, questions, timeout_secs}`. A client
    answers with `approval/resolve` `{approval_id: question_id, decision: "approve",
    arguments: {"answers": {"<question>": "<label>" | [labels]}}}`. A denial, or 30 minutes
    with no answer, means no answer. It reuses the approval registry, so first-writer-wins and
    the timeouts come with it.
- Lab and headless runs have no terminal and no client, so they never see the tool. Benchmarks
  are unchanged.

## Verification

- `ask.rs` unit tests:
  - answers rendered, including multi-select;
  - no answer;
  - four malformed argument shapes refused before asking;
  - typed answers mapped to labels.
- `approver.rs` `a_client_answers_a_question_through_approval_resolve`: an approve with
  `answers` returns them; a deny returns none.
- `ram-server/tests/ask_user.rs`, with a scripted model:
  - with an approver that can answer, the model's `ask_user` call reaches it with the
    question, and the next request carries `Which database? -> Postgres`;
  - with one that cannot, no request offers the tool.
