# ADR 0039: Plugin monitors

Status: accepted, 18 December 2026

## Context

Claude Code plugins can declare monitors (`experimental.monitors`): background commands that keep
running in the session. Each line a monitor prints reaches Claude as a notification. Typical uses
are a deploy watcher, a log tail or a CI poller. Claude Code does not start monitors in `-p`
(non-interactive) mode.

## Decision

- **Where monitors come from:** `experimental.monitors`, or the older top-level `monitors`, in
  `plugin.json`. Either is a `./` path to a JSON array or the array itself; without them,
  `monitors/monitors.json` is read (`Plugin::monitor_entries`).
- **An entry:** `name`, `command` and `description` are required. `when` is `"always"` (the
  default) or `"on-skill-invoke:<skill>"`.
  - The command may use `${CLAUDE_PLUGIN_ROOT}`, `${CLAUDE_PLUGIN_DATA}` and
    `${CLAUDE_PROJECT_DIR}`. `${user_config.*}` is refused, as in Claude Code.
  - The id is `plugin:name`. A bad entry is skipped with a note, which `plugins` shows.
- **Running** (`ram_agent::monitors`):
  - The command runs in the platform shell (`cmd /D /S /C`, or `sh -c`) in the session's working
    directory, outside the sandbox, like hooks: a plugin is installed by the user. It gets no
    extra environment.
  - `always` monitors start at the session's first turn; `on-skill-invoke` monitors start when
    the `skill` tool first loads that skill (`skill` or `plugin:skill`). Each starts once.
  - Each process tree sits in a `ProcessGuard` (a job object on Windows, a process group
    elsewhere). Dropping the session's provider ends every process a monitor started.
- **Output:** stdout and stderr lines go into a feed (at most 200 lines; older ones are counted
  as dropped, and a line is cut at 2,000 characters). Before each model call the feed is drained
  into one logged note, `[monitor plugin:name] line`, so the model sees only what the log has. A
  monitor's end is noted (`exited with code N`), and so is a failure to start.
- **Which sessions run them:** `ServerConfig::monitors` / `AgentOptions::monitors` decide. `run`
  and `serve` turn them on; `exec`, the `-p` equivalent, and subagents do not.
- `ramharness plugins` lists each plugin's monitors.

## Consequences

- Monitor output arrives at the next model step, or at the next turn when the session is idle;
  a monitor does not start a turn on its own.
- **Bug found and fixed:** the plugin root was a `\\?\` verbatim path, and once joined with `/x`
  programs could not open it. Python said `can't open file '\\?\C:\…\deployer/watch.py'`. This
  affected every `${CLAUDE_PLUGIN_ROOT}` expansion. Plugin roots and manifest paths now go
  through `dunce::canonicalize`.

## Verification

- **Unit tests** (`monitors.rs`):
  - entry checks;
  - the line cap with its drop count;
  - one monitor started twice runs once, and reports two lines and its exit code;
  - an `on-skill-invoke` monitor does not start before its skill, and dropping the monitors stops
    the Python child of the shell. Mutation check: with the guard leaked, that test failed.
- **Loop test** `monitor_output_reaches_the_model_as_a_logged_note`: the monitor's line and its
  exit reached the second turn's request, and the log has the note.
- **Live, Gemini 3.5 Flash Lite** (NIM Super VL was queueing at the time):
  - A `deployer` plugin's monitor printed a deploy failure and kept running.
  - Asked about the latest deploy, the model answered `The latest deploy (build 7) failed
    because database migration 0042 timed out.`
  - After the run, no `watch.py` process was left. That was also true when the run was killed by
    a timeout.
