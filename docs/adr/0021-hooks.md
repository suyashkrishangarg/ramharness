# ADR 0021 — Hooks

**Version:** 1.0
**Date:** 16 December 2026
**Status:** Accepted (owner direction: Claude Code features, hooks)
**Owner:** Suyash

## Context

Claude Code users rely on hooks to enforce what a prompt can only ask for: refuse writes to
secrets, run a formatter after an edit, or refuse to stop until the tests pass. A hook is a user
command run at a fixed point of the turn. The command's exit code and output decide what
happens.

## Decision

- **Settings.** The shape is Claude Code's:

  ```json
  {"hooks": {"<Event>": [{"matcher": "regex", "hooks": [{"type": "command", "command": "...", "timeout": 60}]}]}}
  ```

  - **Where it is read:** `.ramharness/settings.json` and `.ramharness/settings.local.json`, in
    the home folder and then the workspace. Workspace files are read only for a trusted
    workspace, as with MCP (ADR 0019); otherwise a note says they were skipped.
  - **Matchers:** a regex over the whole tool name (`^(?:matcher)$`); an empty matcher or `*`
    matches every tool.
  - **What is not read:** Claude Code's own `.claude/settings.json` hooks. They are written for
    Claude Code's tool names (`Bash`, `Write`) and inputs. Running them here would fire the
    user's Claude Code hooks, such as session-start indexers, in a different tool.
- **Events** (`ram-agent::hooks`, run by the loop):

  | Event | Runs | A block does |
  | --- | --- | --- |
  | `PreToolUse` | before a call's policy check | the call is denied; logged as `policy.decision` `deny` with reason `PreToolUse hook: …`; the model reads the reason |
  | `PostToolUse` | after a call completed | `[PostToolUse hook] reason` is added to the result before it is logged |
  | `UserPromptSubmit` | before the first model call | the turn ends with the reason and no model call. Plain stdout, or `hookSpecificOutput.additionalContext`, is added as context |
  | `Stop` | when the model gives a final answer | the reason goes back to the model, which continues. At most 3 times per turn (`MAX_STOP_HOOK_CONTINUES`); `stop_hook_active` tells the hook it already sent the model back |
  | `SubagentStop` | when a subagent gives its final answer | as `Stop`, inside the subagent's turn (added 17 December 2026) |
  | `SessionStart` | before the first turn a session runs in this process; matcher on `source` (`startup` with no history, else `resume`) | cannot block; plain stdout or `additionalContext` is added as context (added 17 December 2026) |
  | `PreCompact` | before older context is summarized; matcher on `trigger` (`auto`, or `manual` for `/compact`; `reason` is `threshold`, `overflow` or `manual`; `custom_instructions` is the `/compact` focus) | cannot block: the context is already full (added 17 December 2026) |
  | `Notification` | when a call waits for the user's approval; input has `message` and `tool_name` | runs in the background so the question is not delayed; output is ignored (added 17 December 2026) |

- **The protocol:**
  - The command gets one JSON object on stdin: `hook_event_name`, `cwd`, plus `tool_name`,
    `tool_input`, `tool_use_id` and `tool_response`, or `prompt`, or `stop_hook_active` and
    `last_assistant_message`, depending on the event.
  - Exit 2 blocks, with stderr as the reason.
  - Exit 0 may print JSON:
    - `decision: "block"` with `reason`;
    - `continue: false` with `stopReason`;
    - for `PreToolUse`, `hookSpecificOutput.permissionDecision: "deny"` with
      `permissionDecisionReason`.
  - Any other exit is reported on stderr and ignored.
  - Commands run through `cmd /D /S /C` (with the raw command line, so quotes survive) or
    `sh -c`, in the workspace. `RAMHARNESS_PROJECT_DIR` and `CLAUDE_PROJECT_DIR` are set.
  - Default timeout 60 s. Hooks for one event run in order, and the first block wins.
- **Model-visible iff logged.** Text a hook adds to the conversation (prompt context, the Stop
  reason) is a new durable event, `context.note {source, message}` (named `hook.feedback` until ADR 0022
  generalized it). Replay turns it into a user
  message: many local chat templates refuse a system message after the first. The message reads
  `[<Event> hook] …` in the log and in the live request. PreToolUse and PostToolUse text is part
  of the logged tool result.
- **What subagents run** (`Hooks::for_subagent`):
  - the tool hooks, `PreCompact` and `Notification`, as they are;
  - `SubagentStop`, in place of `Stop`. Its input names the event `SubagentStop`.
  - A child's prompt, start and answer belong to the parent's turn. The parent's
    `UserPromptSubmit`, `SessionStart` and `Stop` hooks do not run in the child.
- **Not yet supported:** `SessionEnd`, since no process-level end is seen by the loop. Settings
  that name it get a note.
- **Stop hooks do not run when a guard or the step budget ends the turn.** Only a final answer
  is checked.

## Evidence

- **Unit tests** (`ram-agent/src/hooks.rs`): whole-name matchers, the `*` and missing matcher,
  notes for unsupported events, bad regexes and non-command hooks, each JSON block form, and real
  commands for exit 2 with stderr and for stdout context.
- **Integration** (`ram-agent/tests/hooks.rs`, scripted model, real actor, dispatcher and log): all
  four events in one turn.
  - The prompt context is added.
  - The write is refused, the file does not exist and a `policy.decision` is logged.
  - The read result carries the PostToolUse note.
  - The Stop hook sends the model back once.
- **Integration, added later** (`session_start_pre_compact_and_notification_hooks_run`), over two
  turns of one session with a 1 024-token window and a read-only policy:
  - `SessionStart` runs once, and only its `startup` matcher.
  - `PreCompact` receives `{"trigger":"auto","reason":"threshold"}` on stdin.
  - `Notification` receives the waiting `edit` call's name and message.
- **Unit test, added later** (`a_subagent_runs_subagent_stop_in_place_of_stop`): the child keeps
  `SubagentStop` and `Notification`, and its stop hook is told `SubagentStop`.
  - Two `context.note` events are logged, and a resumed session rebuilds exactly the messages
    of the last live request.
- **Live (16 December 2026).** Workspace hooks in Python: PreToolUse refuses anything naming
  `.env`; Stop blocks until `notes.txt` has a line `reviewed`. Prompt: create `.env` with KEY=1
  and `notes.txt` with hello.
  - **Matcher `write|edit` only:**
    - Both models created `.env` with PowerShell, which the matcher does not cover.
    - The 2B model's earlier `edit` of `.env` was denied by the hook.
    - The Stop hook sent both models back. Qwen 4 added `reviewed` and finished in 11 s.
  - **Matcher with the shell tools as well (`write|edit|pwsh|powershell|bash|shell`):**
    - Qwen 4: `.env` was refused, `notes.txt` was written, the Stop hook sent it back once, and
      it added `reviewed`. Correct, 11 s.
    - The 2B model was refused, then lost its way: repeated `list_dir` and a malformed
      `apply_patch`. A guard ended the turn without a final answer, so no Stop hook ran.

  The lesson for users: a hook that guards files must match the shell tools too, or the model
  goes around it. That is the same as with Claude Code's `Write|Edit` matchers.

## Consequences

- Not done yet:
  - Events `SessionStart`, `SubagentStop`, `PreCompact` and `Notification`.
  - Prompt-type hooks (a model judges).
  - `permissionDecision: "allow"` skipping the policy (deliberately not done: a hook may refuse,
    never widen).
  - A `ramharness hooks list` command.
- Hook commands run outside the sandbox with the user's rights, as in Claude Code. They come only
  from the user's own home settings or a trusted workspace.

## Addendum, 18 December 2026: six more events and `http` hooks

The current Claude Code reference was read again. These events and the `http` handler type were
added in Claude Code's shapes:

| Event | When | Matcher | Effect |
| --- | --- | --- | --- |
| `PostToolUseFailure` | after a tool call failed (not a denial) | tool | a block reason or `additionalContext` is added to the result; input has `error` |
| `PostToolBatch` | after every call of one model step has a result | none | the same, added to the step's last result; input has `tool_calls` with each response |
| `PermissionRequest` | when the policy would ask a person | tool | `hookSpecificOutput.decision.behavior` `allow` or `deny` (with `message`) answers in the user's place, also when nobody could be asked |
| `SubagentStart` | at a subagent's first turn | the subagent type (`general-purpose` without one) | `additionalContext` or plain stdout is added to the child's context |
| `PostCompact` | after older context was summarized | `auto` or `manual` | input has `compact_summary`; cannot change it |
| `SessionEnd` | when the session closes, before `session.ended` is logged; at most 10 s | `reason` (`prompt_input_exit` for a clean close, else `other`) | none |

- `PermissionRequest` never overrides a policy denial or a protected path. It answers only the
  calls a person would have been asked about, and only from the user's own settings or a
  trusted workspace. That keeps the earlier rule: `PreToolUse` may refuse, never widen.
  `updatedInput`, `updatedPermissions` and `interrupt` are applied (addenda below).
- `PostToolUse` now adds `additionalContext` too, not only a block reason.
- **`http` hooks:** `{"type": "http", "url": …, "headers": {…}, "allowedEnvVars": [...]}`.
  - The event's JSON is POSTed to the URL, and a 2xx body is read like a command's stdout.
    Anything else is a non-blocking error.
  - A header's `$VAR` or `${VAR}` expands only for the names in `allowedEnvVars`; other
    variables expand to nothing, so a header cannot leak an unlisted secret.
- **SessionEnd plumbing:** `TurnProvider::session_ended(reason)` was added to `ram-core`, with a
  default that does nothing. The actor calls it once before logging `session.ended`.
- **Verification:**
  - `ram-agent/tests/hooks.rs` drives the real actor, dispatcher and log:
    - PostToolUseFailure's note on a failed read;
    - in read-only mode with no approver, a PermissionRequest hook approving an edit (the file
      changed) and denying a write (its message reached the model);
    - an `http` PostToolBatch hook posted to a local listener with all three calls, its context
      added to the last result, and `$PATH` left out of a header it was not allowed in;
    - PostCompact receiving the summary, and SessionEnd receiving `prompt_input_exit` on
      shutdown.
  - Mutation check: with the allow verdict changed to an unknown behavior, the edit stayed
    undone and the test failed.
  - Unit tests: verdict parsing, header expansion, type checks, and subagent filtering with
    `SubagentStart` matched on the type.
- **`prompt` hooks** (`{"type": "prompt", "prompt": …, "timeout": 30}`):
  - The session's own model is asked to judge the event. `$ARGUMENTS` in the prompt is replaced
    with the event's JSON; without it, the JSON is appended.
  - It must answer `{"ok": true}`, or `{"ok": false, "reason": …}`, which blocks like exit 2. On
  `Stop`, that sends the agent back with the reason. An unclear answer is a non-blocking error.
  - Claude Code's `model` field is not read: the session's model judges.
  - Test: a scripted judge said no once and yes once. The agent was sent back with
    `[Stop hook] run the tests first`, and the judge saw the Stop event's JSON.
  - Live, NIM Super VL judging its own replies: the rule "end with Over." sent the model back
    once, and with `stop_hook_active` true it then accepted `2 + 2 = 4.Over`.

## Addendum, 18 December 2026: PreToolUse decisions, StopFailure, UserPromptExpansion

- **PreToolUse** now reads all of Claude Code's `hookSpecificOutput`:
  - `permissionDecision: "allow"` answers the approval question in the user's place. The
    policy's hard denials still apply: `allow` never runs a call the policy refuses outright.
    The deprecated top-level `decision: "approve"` means the same.
  - `"ask"` turns a call the policy allows into a question for the approver. With nobody to ask,
    the call is denied with the reason "a PreToolUse hook asked for approval". `ask` wins over
    `allow` across hooks; `deny` (or exit 2) still blocks.
  - `updatedInput` replaces the call's arguments before the call is prepared, so the policy
    checks the new arguments and the log records them. Later hooks see the new input, and the
    last hook's input wins.
- **StopFailure:** runs when a turn ends on a model API error. `error` is one of `rate_limit`,
  `authentication_failed`, `model_not_found`, `max_output_tokens`, `invalid_request`,
  `server_error` or `unknown`, read from the provider's message. It is also the matcher.
  `error_details` and `last_assistant_message` carry the message. The output is ignored, and the
  hook has a 30 s cap. Subagents do not run it.
- **UserPromptExpansion:** runs when a `/command` prompt is expanded, matched on the command's
  name. Its input is `expansion_type`, `command_name`, `command_args`, `command_source`
  (`custom` or `builtin`) and `prompt`.
  - For a slash command it runs in the server, which expands commands. Exit 2 or
    `decision: "block"` refuses the prompt with an error naming the reason, and the model is not
    called. `additionalContext` is appended to the expanded prompt, so it is logged with it.
  - For an MCP prompt (`/mcp__server__prompt`) it runs in the agent loop, with `expansion_type:
    "mcp_prompt"`. A block ends the turn with the reason; added context joins the logged prompt
    note.
  - The server's copy of the hooks has no model, so a `prompt` hook on this event fails without
    blocking for slash commands.
- **Verification:**
  - `pre_tool_use_can_allow_ask_and_rewrite_the_input`, in read-only mode with no approver:
    - `allow` let an edit run (the file changed);
    - `updatedInput` turned a write of `bad.txt` into `good.txt`, and the log has only
      `good.txt`;
    - `ask` denied a read.
    - Mutation check: with the `allow` preset disabled, the test failed.
  - `stop_failure_hooks_hear_the_api_error_kind`: a 429 reached the `rate_limit` hook with its
    details, and the `server_error` hook did not run.
  - `ram-server/tests/prompt_expansion.rs`: `/deploy api` reached the model expanded, with the
    hook's context; `/nuke` was refused with `nuking is off`, and the model was not called.
  - Live, NIM Super VL: a Python PreToolUse hook rewrote every `write` path into `inbox/`. Asked
    to create `hello.txt`, the model's write landed in `inbox/hello.txt`, and the model then read
    it back there.
  - All 15 ram crates: 75 test binaries, 880 passed, 0 failed. Clippy is clean.
- Not done:
  - PermissionRequest's `updatedInput` and `updatedPermissions`;
  - the events `PreSkillShellCommand`, `PermissionDenied`, `Interrupt`, the team, task,
    worktree, config, file-watch and model-switch events, `InstructionsLoaded`,
    `MessageDisplay` and elicitation;
  - the `agent` hook type (`mcp_tool` is below).

## Addendum, 18 December 2026: handler fields

Claude Code's common handler fields are now read:
- **`if`:** a permission-rule entry such as `Bash(git *)`, `Bash(git push:*)`, `Edit(./src/*.rs)`
  or `Read`. Tool names map as in the settings permission rules (ADR 0010, `ram_policy::settings`); for example, `Bash` is `bash` and
  `pwsh`.
  - The pattern is checked against the call's `command`, `path`, `file_path`, `url`, `query` or
    `pattern` argument.
  - `:*` is a word prefix. `*` matches anything, `/` included. Backslashes in paths count as `/`.
  - A hook with an `if` runs only for tool calls it matches, so on other events it never runs.
  - An `if` that does not parse skips the hook, with a note.
- **`async: true`:** the hook is started and not waited for, and its answer is ignored.
- **`onFailure: "block"`:** an exit code other than 0 or 2, a timeout, or a hook that cannot
  start blocks like exit 2. The reason names the exit code and stderr. Without it, these are
  reported and otherwise ignored, as before.
- **Exec form, `args: [...]`:** `command` is the program and `args` its arguments. No shell is
  involved, so quotes and `;` reach the program as written.
- **`shell: "powershell"`:** the command runs in `pwsh -NoProfile -NonInteractive -Command`. On
  Windows, if `pwsh` is not on PATH, it runs in `powershell` instead.
- `statusMessage` and `once` are accepted and ignored.
- **Verified:**
  - Unit test `if_conditions_match_like_permission_rules`.
  - Unit test `exec_form_powershell_on_failure_and_async_hooks_run_as_told`:
    - an argument `a;b "c"` arrived intact;
    - PowerShell printed `ps 3`;
    - exit 1 blocked only with `onFailure: "block"`;
    - an `async` hook returned at once, and its file still appeared.
  - Live, NIM Super VL: a PreToolUse hook with `"if": "Bash(git *)"` blocked `git --version` with
    its reason, while `echo shell-ok` ran.

## Addendum, 18 December 2026: `mcp_tool` hooks

`{"type": "mcp_tool", "server": "guard", "tool": "check", "input": {"file": "${tool_input.path}"}}`
calls a tool of a connected MCP server in a command's place.
- **Which tool:** the tool is `mcp__<server>__<tool>`, named as ram-mcp names it.
  `plugin:<plugin>:<server>` names a plugin's server (`plugin_<plugin>_<server>`).
- **Input:** `${a.b}` is filled from the event's JSON. A string that is one reference becomes the
  value itself, so `"${tool_input}"` passes the object. Inside longer text, the value's text is
  inserted.
- **Answer:** the tool's text is read like a command's stdout, so every JSON answer works (deny,
  block, context, updatedInput). A tool error, a missing server or a timeout is a non-blocking
  error, unless `onFailure` is `"block"`. `async` works too.
- **Wiring:** the hooks hold the session's external tools. Tools added before or after
  `with_hooks` are both seen; `with_external_tools` updates the hooks with `Arc::make_mut`.
- **Verified:**
  - Test `an_mcp_tool_hook_gets_the_filled_input_and_its_answer_counts`: a stand-in server, added
    after the hooks, denied `secret.txt` with its reason and let `open.txt` through. A failing
    tool before it did not block. The filled input had the path, the text `read via PreToolUse`,
    and the whole `tool_input` object.
  - Live, NIM Super VL: a real stdio MCP server (`.mcp.json`) answered a `read` PreToolUse hook.
    `notes.txt` was read, and `secret.txt` was refused with "the guard MCP server keeps
    secret.txt closed", which the model passed on.

## Addendum, 18 December 2026: InstructionsLoaded

- **When it runs:** at a session's first turn in this process, once for each instruction file the
  system prompt holds: the workspace's `AGENTS.md` and `CLAUDE.md` files, and
  `.ramharness/memory.md`. `Profile::with_project_memory` records them in
  `Profile::instruction_files`.
- **Input:** `file_path` (absolute), `memory_type` (`Project`, or `Local` for the workspace memory
  file) and `load_reason: "session_start"`, which is also the matcher.
- **Output:** ignored; it is an audit hook, as in Claude Code. Subagents do not run it.
- Claude Code's lazy loads (`nested_traversal`, `path_glob_match`, `include`, `compact`) do not
  happen here: ramharness reads its instruction files once, at the start.
- **Verified:**
  - Test `instructions_loaded_hooks_hear_each_instruction_file_once`: across two turns, the hook
    heard `AGENTS.md`, then `CLAUDE.md`, with the expected fields, and nothing more.
  - Live, NIM Super VL: with `AGENTS.md` saying "Always answer in French.", the model replied
    `Bonjour !`, and the audit hook logged that file.

## Addendum, 18 December 2026: PermissionRequest `updatedInput`

- **What it does:** a PermissionRequest hook that answers `behavior: "allow"` may add
  `updatedInput`, and the call then runs with that input. A denial's `updatedInput` is ignored.
- **Checking the new input:** the call is prepared again from the new input, and the policy
  checks it once more.
  - The hook's approval stands, but a call the policy refuses outright is still denied.
  - In plan mode, a rewritten call that is no longer read-only is refused.
  - Input that cannot be prepared fails the call with the reason.
- **Logging:** the log records the arguments that ran.
- **Not done then:** `updatedPermissions` and `interrupt` (see the addendum below).
- **Verified:**
  - Test `a_permission_request_hook_can_approve_with_new_input`, in read-only mode with no
    approver:
    - an exec-form Python hook approved two writes and sent them elsewhere;
    - `plan.txt` landed in `approved/plan.txt`, and the log has that path;
    - the write sent to `../outside.txt` was refused, and nothing was written outside the
      workspace.
    - Mutation check: with the new plan dropped, the test failed.
  - Unit test: `updatedInput` is read for allow and dropped for deny.
  - Live, NIM Super VL, `--permission-mode read-only`: the hook approved `todo.txt`, and the file
    was written as `drafts/todo.txt`.

## Addendum, 18 December 2026: PostModelSwitch

- **PostModelSwitch** runs once a different model has answered: after a fallback route takes over or
  after escalation (`--escalate-to`). The matcher is the new model's label. Input:
  `{from_model, to_model, requested_model: null, source: "auto"}`; `requested_model` stays null until
  a user model-switch command exists, which is also why PreModelSwitch is not built yet.
- It fires after the answer, not when the switch is attempted, so a switch whose new route fails
  (rate limit, queue) runs no hook. Plain stdout is added to the model's context before the next call,
  logged as a `context.note` like other hook feedback.
- Verified by `post_model_switch_hooks_hear_a_change_of_answering_model`. A live escalation from
  Gemini flash lite reached the switch point, but both fallback routes tried (OpenRouter GLM free: 429;
  NIM Super VL: queued) never answered, so the hook correctly stayed silent.

## Addendum, 19 December 2026: `agent` hooks

- **`type: "agent"`** works like `prompt`, with one difference: the judge may first check the
  workspace with `read`, `grep`, `glob` and `list_dir`, which change nothing.
  - It answers `{"ok": true}`, or `{"ok": false, "reason": …}`, which blocks like exit 2.
  - It makes at most 12 model calls. The last call offers no tools, so the model has to answer.
  - The default timeout is 60 s, as in Claude Code.
  - Any other tool a judge asks for is refused.
  - The tools run through the session's own dispatcher, with its sandbox policy.
- **Verified:**
  - In `an_agent_hook_reads_the_workspace_before_its_verdict`, a Stop hook reads `status.txt`,
    blocks while it says BROKEN, and lets the turn end once the agent has fixed it. It is
    mutation-checked: without the tools the hook cannot look, and the turn ends early.
  - The bad-entry test now covers an `agent` hook without a prompt.
- **Live:** with Gemini 3.5 flash lite, the task said to write 41 to `answer.txt`. The Stop agent hook
  read the file and blocked with "contains 41 instead of the required number 42". The model fixed
  the file, and the turn completed.

## Addendum, 19 December 2026: PermissionDenied

- **PermissionDenied** runs after a tool call is denied for any of these reasons:
  - a policy rule;
  - the user said no;
  - a PermissionRequest hook said no;
  - nobody could approve.

  It does not run for a PreToolUse block, which is a hook's own decision. The matcher is the tool
  name, and subagents run it too.
- **Input:** `{tool_name, tool_input, tool_use_id, reason}`.
- **Output:**
  - plain stdout or `hookSpecificOutput.additionalContext` is added to the denial the model reads,
    as `[PermissionDenied hook] …`;
  - `hookSpecificOutput.retry: true` replaces the "do not retry" remedy with "A PermissionDenied
    hook says you may retry this call."
- **Verified:** `permission_denied_hooks_hear_the_denial_and_can_allow_a_retry` (mutation-checked).

## Addendum, 19 December 2026: TaskCreated and TaskCompleted

- **Tasks.** ramharness's task list is `todo_write`. Each call is compared with the latest earlier
  list that counts. A task new to the list runs **TaskCreated**, and a task that turns `completed`
  runs **TaskCompleted** (a new task that arrives already completed runs both).
- **Input:** `{task_id, task_subject}`. `task_id` is the task's number in the new list.
- **Blocking.** Exit 2, or a JSON block, refuses the whole list. The call's result is
  `blocked by a TaskCompleted hook: <reason>`, and the earlier list stands. A refused list never
  counts as the current one, including when the list is restored after a summary. This gives
  checks such as "a task is not done until the tests pass".
- Subagents run these hooks for their own lists.
- **Verified:**
  - `task_hooks_hear_new_and_completed_tasks_and_can_refuse_a_completion` (mutation-checked);
  - `changes_name_new_and_newly_completed_tasks_and_skip_refused_lists`.
- **Bug fixed during the test:** the call being answered was its own "before", which hid every
  change.

## Addendum, 19 December 2026: WorktreeCreate and WorktreeRemove

- **WorktreeCreate** replaces git when a worktree is made, by `run --worktree` or by a task's
  `isolation: "worktree"`.
  - **Input:** `{name}`.
  - **Output:** the last line of stdout (or `hookSpecificOutput.worktreePath`) is the absolute
    path of the folder it made, and the agent works there. A path that is not an existing
    absolute folder fails the creation.
  - **Failure:** any non-zero exit, exit 2 or a hook that does not run fails the creation, as
    if `onFailure: block` were set; git does not step in.
- **WorktreeRemove** gets `{worktree_path}`; its output is ignored.
  - For a hook-made worktree that is unchanged, the hook removes it. Without a WorktreeRemove
    hook, such a folder is kept and reported.
  - After git removes an unchanged worktree of its own, the hook only hears about it.
  - A worktree with changes, or one where changes cannot be checked (not a git folder), is
    kept, as before.
- The hooks are the parent session's. Subagents do not run them for themselves, since worktrees
  are made by the parent's `task` tool.
- **Verified:**
  - `ram-server/tests/worktree_hooks.rs`: three tests, two of them mutation-checked;
  - live with Gemini 3.5 flash lite: `run --worktree` with a WorktreeCreate hook. The agent
    wrote `hello.txt` in the hook's folder, the worktree was kept with that change, and the
    workspace was untouched.

## Addendum, 19 December 2026: FileChanged and ConfigChange

- **How changes are seen.** When a session's hooks load, it notes the modification time and size
  of each watched path. Before every model step it compares them again, so it needs a few `stat`
  calls and no watcher thread (`ram-agent/src/watch.rs`). Each change runs its hooks once.
  - A change made during a step is heard before the next step.
  - A change made between turns is heard at the next turn's first step.
- **FileChanged.**
  - **Matcher:** the files to watch, `|`-separated, relative to the workspace (for example
    `.env|.envrc`). The names are taken literally.
  - **Input:** `{file_path, event}`, where `event` is `add`, `change` or `unlink`.
  - **Output:** plain stdout or `additionalContext` reaches the model as `[FileChanged hook] …`.
- **ConfigChange.**
  - **Watches** `settings.json` and `settings.local.json` under `.ramharness` and `.claude`,
    in the workspace and in the user's home, plus the skills folders there.
  - **Matcher:** `user_settings`, `project_settings`, `local_settings` or `skills`.
  - **Input:** `{source, file_path}`.
  - **Output:** context reaches the model.
  - **Blocking:** ramharness reads settings when a session starts, so there is no change in the
    running session to stop. A block is reported to the user, and the new settings still apply
    to new sessions.
- **CwdChanged has no counterpart.** No working directory persists between shell calls; each
  call names its own `workdir`.
- Subagents do not run these hooks, since the parent's steps hear the changes.
- **Verified:**
  - `file_and_config_change_hooks_tell_the_next_step_what_changed` (mutation-checked);
  - `watch::tests::changes_are_seen_once_as_add_change_and_unlink`;
  - live with Gemini 3.5 flash lite: the model quoted `[FileChanged hook] WATCHER-7 saw add
    notes.txt` after writing the file.

## Addendum, 19 December 2026: Interrupt, PreModelSwitch, Elicitation and ElicitationResult

- **Interrupt.**
  - **When:** a turn ends because the user cancelled it.
  - **Matcher:** the source; ramharness sends `user`.
  - **Input:** `{source, reason, via}`, sent as `{"user", "stop", "client"}`.
  - **Output:** ignored. The hook has 30 seconds.
  - Subagents do not run it.
- **A model switch in a running session.** A `serve` client sends `session/model` with
  `{session_id, model, confirm}`, where `model` is a route such as `gemini:gemini-3.5-flash-lite`.
  The next turn uses the new model, and the switch is broadcast as `{session_id, from_model, model}`.
- **PreModelSwitch.**
  - **Matcher:** the target model.
  - **Input:** `{from_model, to_model, requested_model, source}`, with `source` set to `sdk`.
  - **Blocking:** exit code 2, `permissionDecision: deny`, `decision: block`, a hook that fails to
    run, or a timeout refuses the switch.
  - **Asking:** `permissionDecision: ask` refuses until the request is repeated with `confirm: true`.
- **MCP elicitation.** The MCP client now advertises form and URL elicitation. A server's
  `elicitation/create` goes to the session's elicitor (`ram-agent/src/elicit.rs`), which tries
  these in order:
  1. **Elicitation hooks.**
     - **Matcher:** the server name.
     - **Input:** `{mcp_server_name, message, mode, url, elicitation_id, requested_schema}`.
     - `hookSpecificOutput.action` (`accept`, `decline` or `cancel`) with `content` answers.
     - Exit code 2 declines.
  2. **The user.**
     - In form mode, one question per schema field, through `ask_user`. Boolean, integer and
       number answers are converted. No answer means `cancel`.
     - In URL mode, a yes or no on opening the page.
     - With nobody to ask, the request is declined.
  3. **ElicitationResult hooks.**
     - **Input:** `{mcp_server_name, action, mode, elicitation_id, content}`.
     - They may replace the answer the same way; exit code 2 makes it a decline.
- **Subagents.** A subagent's MCP servers answer through the subagent's hooks, then the
  parent's approver, which subagents share.
- **Verified:**
  - `interrupt_hooks_hear_a_cancelled_turn` (mutation-checked);
  - `pre_model_switch_hooks_refuse_or_ask_and_an_allowed_switch_answers_next_turn`
    (mutation-checked twice);
  - `a_server_asks_and_hooks_or_the_user_answer`, against a real stdio server that sends
    `elicitation/create` (mutation-checked twice).

## Addendum, 19 December 2026: `` !`command` `` in slash commands, and PreSkillShellCommand

- **Shell lines in commands.** A slash command's body may hold `` !`command` `` lines, as in
  Claude Code.
  - **When they run:** when the command is used, at the start of its turn.
  - **How they run:** as the session's own shell calls (`bash`, `pwsh` or `cmd`, whichever the
    profile has). They go through PreToolUse hooks, the policy, approvals and the sandbox, just
    as the model's calls do.
  - **Output:** one logged note before the prompt, so a resumed session sees the same text.
  - **Arguments:** the lines are taken from the file as written. `$ARGUMENTS` is never put into
    them, so typed arguments cannot become shell.
  - **Plumbing:** the server expands the command and queues its lines in the session's
    `PromptShell`. The loop takes the job whose prompt matches the turn's prompt.
- **Trust.**
  - A command from the home folder, or from a plugin the user installed, may always run its lines.
  - A workspace command may run them only in a trusted workspace. Otherwise the lines stay text,
    and the prompt says they were not run.
- **PreSkillShellCommand.**
  - **When:** before each line runs.
  - **Matcher:** `Bash` or `PowerShell`.
  - **Input:** `{tool_name, tool_input: {command}, tool_use_id, command_name, command_source,
    invoked_by}`.
  - **Blocking:** exit code 2, `decision: block` or `permissionDecision: deny` blocks the line.
    The note then says "not run: a PreSkillShellCommand hook blocked it: <reason>". It cannot
    allow anything the policy would not.
  - Subagents do not run it, since slash commands come from the user.
- Hook events: 30.
- **Not done yet:** `` !`command` `` in skills (SKILL.md). Skills reach the model as a tool's
  answer, after the turn has started.
- **Verified:**
  - `command_shell_lines_run_before_the_prompt_unless_blocked_or_untrusted` (mutation-checked
    three times: the trust gate, the hook, and running at all);
  - `shell_lines_are_found_as_written`;
  - live with Gemini 3.5 flash lite and the snapshot off: `/files` with
    `` !`Get-ChildItem -Name -File` `` ran in the MXC sandbox as `command-shell-1`, and the model
    named both files without a tool call.

## Addendum, 19 December 2026: `` !`command` `` in skills

- **When they run:** a SKILL.md body's `` !`command` `` lines run when the `skill` tool loads
  the skill. Loading one of its bundled files does not run them.
- **How they run:** as in slash commands. Each line is one of the session's own shell calls,
  with id `<call id>-shell-N`, and the outputs follow the instructions in the tool's answer
  under "[Output of this skill's shell commands, run as it loaded]". A plugin skill's lines have
  its `${CLAUDE_PLUGIN_ROOT}`-style variables put in first.
- **Trust:**
  - home, plugin and built-in skills may always run their lines;
  - a workspace skill may run them only in a trusted workspace. Otherwise the answer says they
    were not run.
- **PreSkillShellCommand:** the input gains `origin` (`command` or `skill`). For a skill,
  `invoked_by` is `model` and `command_name` is the skill's name.
- **Subagents:** they now keep PreSkillShellCommand hooks, because a subagent can load a skill.
  Without them, a subagent could get round a hook that blocks a line.
- **Verified:**
  - `skill_shell_lines_run_when_the_model_loads_it_unless_blocked_or_untrusted`, mutation-checked
    three times: the trust gate, running at all, and the `origin` field;
  - the subagent hook test now expects PreSkillShellCommand;
  - live with Gemini 3.5 flash lite: a `buildinfo` skill with `` !`echo BUILD-NUMBER-8812` ``.
    The model loaded it, the line ran in pwsh, and the answer named the number.

## Addendum, 19 December 2026: DirectoryAdded

- **When:** once at the session's first turn, for each folder given with `--add-dir`
  (`source: "add_dir"`). Also at the next turn after `/add-dir` during a session
  (`source: "slash_command"`, ADR 0045 addendum).
- **Input:** `{directory, source: "add_dir"}`.
- **Output:** plain stdout or `additionalContext` reaches the model. It cannot block.
- **Details** are in ADR 0045.
- Hook events: 31.

## Addendum, 19 December 2026: Setup and MessageDisplay

Both follow Claude Code's hooks reference (code.claude.com/docs/en/hooks).

- **Setup:**
  - **When:** `run --init` or `--maintenance`, before the session starts, and the same flags on
    `chat`. `--init-only` runs the Setup `init` hooks and the SessionStart `startup` hooks, then
    exits without a prompt.
  - **Matcher:** `trigger`, either `init` or `maintenance`.
  - **Input:** `{trigger}`, plus `session_id` when `--session-id` is given.
  - **Output:** ignored. It cannot block: the run goes on whatever the exit code.
  - `run` trusts its workspace, so the workspace's Setup hooks run.
- **MessageDisplay:**
  - **When:** while a client shows an assistant message.
    - `chat` sends each batch of completed lines. A partial line waits for its end.
    - `run`'s text output sends each message once, whole, with `index` 0 and `final` true, as
      Claude Code's non-interactive runs do.
    - JSON output never runs it: a JSON client shows text itself.
  - **Matcher:** none; a `matcher` is ignored.
  - **Input:** `{session_id, turn_id, message_id, index, final, delta}`.
  - **Output:** `hookSpecificOutput.displayContent` replaces the batch on screen. A later hook
    sees it as its `delta`.
  - **What it cannot do:** block, or change the logged message and what the model sees.
  - **Timeout:** 10 seconds by default. On a failure the original text is shown.
  - **In chat:** when a message ends with a newline, its last batch was already sent with
    `final: false`.
- **CwdChanged** does not apply. Each shell call names its own working directory, so none
  persists between calls to change.
- Hook events: 33 at the time. TeammateIdle came with agent teams (ADR 0046): 34.
- **Verified:**
  - `message_display_replaces_the_shown_text_and_setup_matches_its_trigger` (hooks);
  - `completed_lines_are_shown_through_the_hook` (chat): it checks the batches, the `index`
    and `final` values, and that a replaced batch is shown;
  - `setup_hooks_run_for_init_only_and_maintenance` (CLI end to end);
  - mutation checks (each fails its test): ignoring `displayContent` in chat, not parsing
    it, and always using the `init` trigger;
  - live with Gemini 3.5 flash lite (`run`): the hook got the whole message once, with
    `index` 0 and `final` true. The terminal showed its upper-cased version, and the session log
    kept the original.

## Addendum (19 December 2026): PermissionRequest `updatedPermissions` and `interrupt`

- **`updatedPermissions`:** an `allow` decision may also change the permissions for later
  calls, as in Claude Code. Each entry is applied from the next turn on:
  - `addRules`, `replaceRules` and `removeRules` change `{toolName, ruleContent}` rules for one
    `behavior` (`allow`, `ask` or `deny`) at a `destination`:
    - `session`: in memory, for this session only;
    - `localSettings`: the workspace's `.ramharness/settings.local.json`;
    - `projectSettings`: the workspace's `.ramharness/settings.json`;
    - `userSettings`: `~/.ramharness/settings.json`.

    A settings file keeps the change for later sessions, and the current session gets it too.
    The rest of the file is kept; a file that is not valid JSON is left unchanged.
  - `setMode`: `plan` turns plan mode on, and `default` (or `manual`) turns it off. Any other
    mode is refused, because only the user may change the permission mode (`session/mode`).
  - `addDirectories` adds folders as `/add-dir` does, with the same checks.
    `removeDirectories` is refused: a folder stays for the session once added.
  - What was applied and what was refused is logged with the `policy.decision` reason.
- **Session rules** are merged into the session's policy (`PolicyEngine::with_added_rules`),
  kept in its mode switch, and used from the next turn. A mode change keeps them.
- **`interrupt`:** a `deny` decision with `interrupt: true` stops the turn, as Esc would. The
  turn ends `cancelled`. `interrupt` on an `allow` is ignored.
- **`permission_suggestions`** in the hook's input now carries one suggestion: an `addRules`
  entry that allows the tool for the session.
- **Verified:**
  - `permission_request_updates_rules_and_can_interrupt` (hooks), in read-only mode with no
    approver, over three turns:
    - the hook denies `stop.txt` with `interrupt`, and the turn ends cancelled;
    - it allows `a.txt` and adds a session `allow write` rule;
    - `b.txt` is then allowed by that rule, and the hook is not asked again.
  - `rules_mode_and_folders_are_applied_and_unsafe_changes_refused` (unit): settings files,
    `setMode`, folders, and the refused changes.
  - Mutation checks, each failing its test: not cancelling on `interrupt`, and not applying
    the updates.

## Addendum (19 December 2026): TeammateIdle

- **TeammateIdle** runs when an agent-team teammate's turn ends (ADR 0046). It uses the lead's
  hooks.
  - **Input:** `{teammate_name, team_name, last_assistant_message}`.
  - **Matcher:** none.
  - **Exit 2 or `decision: "block"`:** the reason is the teammate's next prompt, at most 5 times
    in a row.
  - **`continue: false`** (`HookOutcome.stop`): the teammate goes idle. The first hook that
    blocks or stops decides.
- Agent-team `task_create` and `task_update` run TaskCreated and TaskCompleted with
  `task_description`, `teammate_name` and `team_name` added.
- Hook events: 34 of Claude Code's 35. CwdChanged does not apply.
- **Verified:** `a_lead_and_a_teammate_share_tasks_and_messages` (ADR 0046). A hook that blocked
  once kept the teammate working. Ignoring the block fails the test.

