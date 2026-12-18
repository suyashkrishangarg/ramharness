# ADR 0020 — Subagents through the `task` tool

**Version:** 1.0
**Date:** 16 December 2026
**Status:** Accepted (owner direction: Claude Code features, subagents)
**Owner:** Suyash

## Context

Claude Code's Task tool lets the model hand a self-contained job to a fresh agent. The job's
searching and reading stays out of the parent's context, and several jobs run at once. The
harness had every part a child needs: the actor, the per-session provider build
(`ProviderSpec::build_for`) and the external-tool seam from ADR 0019. What it lacked was a tool
that starts a child.

## Decision

- **One tool, `task {description?, prompt}`, from `ram-server::subagent::Subagents`.** It
  implements `ExternalTools`. `build_for` adds it when `AgentOptions.subagents` names a
  sessions root and the parent's id. The server sets that for every session it builds; the
  `chat` profile has no tools, so it gets no `task`.
- **A child is a full session.**
  - It gets its own event log under the same root, named `<parent>-task-<n>`. Ids already on
    disk are skipped, so a resumed parent never reopens an old child.
  - It gets the parent's provider, routing, profile, permission mode, trust, approver and
    checkpoints.
  - Its context is fresh: it holds only the prompt.
  - Model-visible iff logged holds on both sides: the child's log records everything it did, and
    the parent's log records the child's final answer as the tool result, followed by a
    `[subagent session <id>]` note that points to the child's log.
- **Children cannot start subagents.** Their options have `subagents = None`, so recursion is
  impossible.
- **No policy or checkpoint on the delegation itself.** `policy_class` returns `None`. The
  child's own calls go through the same policy and checkpoints as the parent's.
- **Parallel by default.** External calls in one step already run in a `JoinSet` (ADR 0019). A
  child may run for up to 900 s (`SUBAGENT_TIMEOUT`, the per-source `timeout`).
- **A brief opens every child prompt (`BRIEF`).** It tells the child that its final reply is all
  the parent will see, and asks it to quote exact values, names and paths.

## Evidence

- `ram-server/tests/subagents.rs` uses a scripted SSE model. The parent starts two tasks in one
  step and gets its final answer.
  - Both child logs exist.
  - The parent's request offers `task` and the children's requests do not.
  - The parent's last request carries both children's answers and the session notes.
- **Live (16 December 2026).** The workspace holds `alpha/` and `beta/`, three files each, with
  one `CODE:` line hidden in each folder. The prompt asks the agent to start two subagents in one
  step and report both codes.

  | Model | Before the brief | With the brief |
  | --- | --- | --- |
  | NIM Qwen 4 (`qwen/qwen4-35b-a3b`) | correct, 11.0 s | correct |
  | raminfer Qwen3.5-2B Q8 | wrong beta code | correct in 3/3 runs (run in parallel on one root) |

  Both models issued the two calls in one step. In the failed 2B run before the brief, the beta
  child's grep output held `BETA-3366`, but its final reply said only "Found it in `beta/l3.txt`
  at line 2." The parent then made up `CODE: CODE:`. The brief fixed this.

## Consequences

- Children show up in the session list as ordinary sessions, under their `-task-<n>` ids.
- Two children may edit the same file. The tool's description asks the model to give parallel
  tasks work on separate files; nothing enforces it. Worktree isolation is planned with the
  background-task work.
- Not done yet:
  - ~~A per-agent model~~ and ~~a per-child route~~: done, see the addendum below.
  - Streaming a child's progress to the parent's clients.

## Addendum (17 December 2026): custom agent types

- **Files.** Markdown in `.ramharness/agents/` or `.claude/agents/` (Claude Code's format), in the
  workspace first, then the home folder (`ram-agent/src/agents.rs`). Frontmatter: `name` (default:
  the file name), `description` (required), `tools` (comma list or YAML list), `model` (read, not
  used). The body is the agent's prompt.
- **Use.** With agents defined, `task` gains `subagent_type` (an enum of the names) and its
  description lists each agent. `general-purpose`, or no type, is the plain child. An unknown
  type is refused with the known names.
- **The child.** The agent's body is appended to the child's system prompt
  (`SessionOverrides.append_system_prompt`). `tools` becomes `SessionOverrides.only_tools`, in
  Claude Code names mapped as in settings rules (`Read` is read, glob, grep, list_dir and
  view_image; `Bash` is bash and pwsh; `TodoWrite` is todo_write) or ramharness names.
  `Profile::with_only_tools` keeps only those, external tools (MCP, `web_fetch`) are filtered
  the same way, and the loop answers a call to any other tool with `unknown_tool`. An agent can
  only lose tools, so workspace agents need no trust decision.
- **Listing.** `ramharness agents [--workspace DIR] [--json]`.
- **Tests.** `agents_are_found_parsed_and_the_workspace_wins` (parsing, precedence, skipped
  files); `a_custom_agent_type_gets_its_prompt_and_only_its_tools` (the parent is offered the
  type; the child's request has the agent prompt, offers read and glob, and none of bash, pwsh,
  edit, apply_patch, todo_write or web_fetch); `agents_lists_the_workspace_agent_types`.
- **Live, NIM Super VL.** Asked to use a `counter` agent (tools `Read, Glob`), the parent called
  `task` with `subagent_type: "counter"`. The child called only glob and read and answered 7,
  which is correct. It left out a marker word its prompt asked for: the model did not follow
  that line.

## Addendum (18 December 2026): an agent's `model:` line picks its route

Claude Code lets an agent file name its model (`model: haiku`, `inherit`). ramharness now
honours it (`route_for` in `ram-server/src/subagent.rs`):

- none or `inherit`: the parent's route;
- a name in the routing file's new `models` map (`"models": {"haiku": "nim:…bolt-e4b"}`):
  that route, so Claude Code agent files run unchanged on chosen routes;
- `haiku`, `sonnet`, `opus`, `fable` not mapped: the parent's route (a Claude name means
  nothing on another provider);
- `provider:model` with a known provider: that route;
- anything else: a model of the parent's provider, keeping its endpoint and key.

**Trust.** Choosing another provider sends the workspace's code there, and the routing file
is never read from a workspace for that reason (ADR 0025). So an agent from the workspace may
change the model but not the provider: such a call answers `policy_denied` with the remedy
(map a name in `models`, or move the agent to the home folder). Home-folder agents may name
any provider. A child on another route drops the parent's variant, which tunes the parent's
route.

**Tests.** `an_agents_model_line_picks_its_route` (every rule above, including the refusal
and an Ollama-style `qwen3:8b`); `a_custom_agent_type_gets_its_prompt_and_only_its_tools`
now gives the agent `model: small-model` and checks the child's request names it while the
parent's names `test-model`; `bad_configs_are_refused` covers a bad `models` route.

**Live, NIM.** A workspace agent `counter` with `model: qwen/qwen4-35b-a3b` under a Super VL
parent: the parent's log records `nim:nvidia/nemotron-3.5-super-vl-120b-a12b`, the child's
(`-task-1`) records `nim:qwen/qwen4-35b-a3b`, and the answer (3 files) was correct.

## Addendum, 18 December 2026: `send_message`

- **The tool.** Claude Code's SendMessage: `send_message {to, message}` continues a subagent that
  finished. A task result already ends with `[subagent session ID]`; that ID is `to`.
- **How it runs.** The child's session is reopened from its own log, so the child keeps everything
  it read and did. `message` becomes its next prompt, without the subagent brief. The child runs with
  what it was started with: route, agent type and options. Children from before a parent resume run
  as general agents. A child whose unchanged worktree was removed continues in the workspace. The
  parent's current plan and permission mode apply.
- **Limits:**
  - Only the parent's own children (`<parent>-task-N`) can be addressed; any other id is
    `invalid_arguments`.
  - A child still running (a background task) is `subagent_busy`; read it with `job_output` first.
- **Verified:**
  - `send_message_continues_a_finished_subagent_with_its_history` (mutation-checked: without the
    log history the child does not remember);
  - `send_message_refuses_a_session_that_is_not_its_child`.
